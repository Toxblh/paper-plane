//! Stories: a few active ones, the own archive, and who looked at them.

use super::*;

/// Posters with active stories, in the order of the strip, with their ids.
const ACTIVE: &[(i64, &[i32])] = &[(ME, &[3]), (ALICE, &[1, 2]), (DARIA, &[1]), (CHANNEL_CHAT, &[1])];

/// A story fixture: poster, id, a time offset, two colours and a caption.
type StoryFixture = (i64, i32, i32, [u8; 3], [u8; 3], &'static str);

impl World {
    pub(super) fn populate_stories(&mut self) {
        let stories: [StoryFixture; 7] = [
            (ALICE, 1, 60 * 5, [240, 150, 90], [90, 60, 150], "Sunrise from the saddle"),
            (ALICE, 2, 60 * 2, [60, 140, 200], [220, 240, 250], "Above the clouds by nine"),
            (DARIA, 1, 60 * 7, [50, 120, 80], [230, 220, 140], "Hut is open again!"),
            (CHANNEL_CHAT, 1, 60 * 9, [30, 60, 120], [240, 170, 90], "This weekend: clear until 15:00"),
            (ME, 3, 60 * 3, [250, 190, 80], [220, 90, 110], "Packing for Saturday"),
            // Expired ones, kept in the own archive.
            (ME, 2, 60 * 24 * 12, [100, 80, 170], [240, 180, 200], "Last light on the ridge"),
            (ME, 1, 60 * 24 * 40, [40, 110, 130], [200, 230, 210], "First snow"),
        ];
        for (chat_id, id, ago, from, to, caption) in stories {
            let photo = self.photo(&format!("story-{chat_id}-{id}"), 720, 1280, from, to);
            let own = chat_id == ME;
            let poster = if chat_id > 0 { user_sender(chat_id) } else { chat_sender(chat_id) };
            let interaction = own.then(|| {
                obj(
                    "storyInteractionInfo",
                    j!({
                        "view_count": 4 + id, "reaction_count": 2,
                        "recent_viewer_user_ids": [ALICE, DARIA, BORIS],
                    }),
                )
            });
            let story = obj(
                "story",
                j!({
                    "id": id,
                    "poster_chat_id": chat_id,
                    "poster_id": json(poster),
                    "date": NOW - ago * 60,
                    "is_posted_to_chat_page": own && id != 2,
                    "can_be_deleted": own, "can_be_edited": own, "can_be_forwarded": true,
                    "can_be_replied": !own && chat_id > 0, "can_set_privacy_settings": own,
                    "can_toggle_is_posted_to_chat_page": own, "can_get_interactions": own,
                    "interaction_info": interaction,
                    "privacy_settings": obj("storyPrivacySettingsContacts", j!({})),
                    "content": obj("storyContentPhoto", j!({ "photo": json(photo) })),
                    "caption": ftext(caption),
                }),
            );
            self.stories.insert((chat_id, id), story);
        }
        for (user_id, _) in ACTIVE {
            if let Some(user) = self.users.get_mut(user_id) {
                user.active_story_state = Some(if *user_id == ME {
                    enums::ActiveStoryState::Read
                } else {
                    enums::ActiveStoryState::Unread
                });
            }
        }
    }

    pub(super) fn answer_stories(&mut self, name: &str, request: &Value) -> Option<Reply> {
        let int = |key: &str| int(request, key);
        Some(match name {
            "getStory" => {
                let key = (int("story_poster_chat_id"), int("story_id") as i32);
                Reply::new(self.stories.get(&key)?.clone())
            }
            "getChatActiveStories" => Reply::new(self.active_stories(int("chat_id"))?),
            "loadActiveStories" => {
                let main = request["story_list"]["@type"] != "storyListArchive";
                if !main || std::mem::replace(&mut self.active_stories_sent, true) {
                    return Some(not_found());
                }
                Reply::ok().with_updates(self.active_stories_updates())
            }
            "getChatArchivedStories" | "getChatPostedToChatPageStories" => {
                let chat_id = int("chat_id");
                let from = int("from_story_id") as i32;
                let posted_only = name == "getChatPostedToChatPageStories";
                let all: Vec<&Value> = self
                    .stories
                    .iter()
                    .rev()
                    .filter(|((chat, _), story)| {
                        *chat == chat_id && (!posted_only || story["is_posted_to_chat_page"] == true)
                    })
                    .map(|(_, story)| story)
                    .collect();
                let stories: Vec<&Value> = all
                    .iter()
                    .filter(|story| from == 0 || story["id"].as_i64().unwrap_or_default() < from as i64)
                    .take(int("limit").max(1) as usize)
                    .copied()
                    .collect();
                Reply::new(obj("stories", j!({ "total_count": all.len(), "stories": stories })))
            }
            "getStoryInteractions" => {
                let interactions: Vec<Value> = [(ALICE, 20, Some("❤")), (DARIA, 45, Some("🔥")), (BORIS, 90, None), (CHEN, 130, None)]
                    .into_iter()
                    .map(|(user_id, ago, reaction)| {
                        obj(
                            "storyInteraction",
                            j!({
                                "actor_id": json(user_sender(user_id)),
                                "interaction_date": NOW - ago * 60,
                                "type": obj("storyInteractionTypeView", j!({
                                    "chosen_reaction_type": reaction.map(messages::emoji_reaction_type),
                                })),
                            }),
                        )
                    })
                    .collect();
                Reply::new(obj(
                    "storyInteractions",
                    j!({ "total_count": interactions.len(), "total_reaction_count": 2, "interactions": interactions }),
                ))
            }
            "canPostStory" => Reply::new(obj("canPostStoryResultOk", j!({ "story_count": 1 }))),
            "setStoryReaction" => {
                let key = (int("story_poster_chat_id"), int("story_id") as i32);
                let story = self.stories.get_mut(&key)?;
                story["chosen_reaction_type"] = request["reaction_type"].clone();
                let story = story.clone();
                Reply::ok().with_updates(vec![obj("updateStory", j!({ "story": story }))])
            }
            _ => return None,
        })
    }

    fn active_stories(&self, chat_id: i64) -> Option<Value> {
        let (index, (_, ids)) = ACTIVE.iter().enumerate().find(|(_, (chat, _))| *chat == chat_id)?;
        let infos: Vec<Value> = ids
            .iter()
            .filter_map(|id| {
                let story = self.stories.get(&(chat_id, *id))?;
                Some(obj("storyInfo", j!({ "story_id": id, "date": story["date"] })))
            })
            .collect();
        Some(obj(
            "chatActiveStories",
            j!({
                "chat_id": chat_id,
                "list": obj("storyListMain", j!({})),
                "order": 1000 - index as i64,
                "can_be_archived": chat_id != ME,
                "max_read_story_id": if chat_id == ME { ids.iter().max().copied().unwrap_or_default() } else { 0 },
                "stories": infos,
            }),
        ))
    }

    pub(super) fn active_stories_updates(&self) -> Vec<Value> {
        let mut updates: Vec<Value> = ACTIVE
            .iter()
            .filter_map(|(chat_id, _)| self.active_stories(*chat_id))
            .map(|stories| obj("updateChatActiveStories", j!({ "active_stories": stories })))
            .collect();
        updates.push(obj(
            "updateStoryListChatCount",
            j!({ "story_list": obj("storyListMain", j!({})), "chat_count": ACTIVE.len() }),
        ));
        updates
    }
}
