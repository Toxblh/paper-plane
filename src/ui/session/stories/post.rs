//! Posting a story and editing an own one: file choice, privacy, caption,
//! active period.
//!
//! The file is handed to TDLib as it is. TDLib documents 1080×1920 photos
//! and 720×1280 H.265 MPEG-4 videos of at most 60 seconds; nothing is
//! cropped or transcoded here, so the server may refuse other files (the
//! refusal arrives as `updateStoryPostFailed` and is shown as a toast).

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;

use crate::i18n::ngettext_f;
use crate::model;
use crate::model::story::StoryPrivacy;
use crate::model::story::StoryPrivacyKind;
use crate::strings;
use crate::ui;
use crate::ui::session::profile;
use crate::utils;

/// Longest video TDLib accepts as a story, in seconds.
const MAX_VIDEO_DURATION: f64 = 60.0;

/// Whether a file is posted as a photo or as a video, from its MIME type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MediaKind {
    Photo,
    Video,
}

pub(crate) fn media_kind(content_type: &str) -> Option<MediaKind> {
    if content_type.starts_with("image/") {
        Some(MediaKind::Photo)
    } else if content_type.starts_with("video/") {
        Some(MediaKind::Video)
    } else {
        None
    }
}

/// "6 hours", "24 hours".
pub(crate) fn active_period_label(seconds: i32) -> String {
    let hours = seconds / 3600;
    ngettext_f(
        "{num} hour",
        "{num} hours",
        hours.max(0) as u32,
        &[("num", &hours.to_string())],
    )
}

/// "Nobody" / "3 users".
fn user_count_label(count: usize) -> String {
    if count == 0 {
        gettext("Nobody")
    } else {
        ngettext_f(
            "{num} user",
            "{num} users",
            count as u32,
            &[("num", &count.to_string())],
        )
    }
}

async fn is_premium(session: &model::ClientStateSession) -> bool {
    matches!(
        tdlib::functions::get_option("is_premium".to_owned(), session.client_().id()).await,
        Ok(tdlib::enums::OptionValue::Boolean(data)) if data.value
    )
}

type Callback = Rc<dyn Fn()>;

/// A callback that is handed out before its body exists: the returned
/// callback runs whatever is stored in the slot at that time. Lets the
/// privacy rows revalidate a button that is wired up after them.
fn late_callback() -> (Rc<RefCell<Option<Callback>>>, Callback) {
    let slot: Rc<RefCell<Option<Callback>>> = Default::default();
    let callback: Callback = Rc::new(clone!(
        #[strong]
        slot,
        move || {
            let body = slot.borrow().clone();
            if let Some(body) = body {
                body();
            }
        }
    ));
    (slot, callback)
}

/// A page to tick users among the contacts. `selected` is updated live.
fn user_list_page(
    nav: &profile::Nav,
    title: &str,
    selected: Rc<RefCell<Vec<i64>>>,
    on_change: Rc<dyn Fn()>,
) -> adw::NavigationPage {
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .build();
    list.add_css_class("boxed-list");

    let search = gtk::SearchEntry::builder()
        .placeholder_text(gettext("Search contacts"))
        .build();
    list.set_filter_func(clone!(
        #[weak]
        search,
        #[upgrade_or]
        true,
        move |row| {
            let query = search.text();
            row.downcast_ref::<adw::ActionRow>().is_none_or(|row| {
                profile::user_matches(&row.title(), &row.subtitle().unwrap_or_default(), &query)
            })
        }
    ));
    search.connect_search_changed(clone!(
        #[weak]
        list,
        move |_| list.invalidate_filter()
    ));

    let status = adw::StatusPage::builder()
        .icon_name("system-users-symbolic")
        .title(gettext("Loading…"))
        .build();
    status.add_css_class("compact");
    list.set_visible(false);

    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .build();
    content.append(&search);
    content.append(&status);
    content.append(&list);
    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&adw::Clamp::builder().child(&content).build())
        .build();
    let (page, _header) = profile::page(title, &scrolled);

    let session = nav.session().clone();
    let me = session.me_().id();
    utils::spawn(clone!(
        #[weak]
        list,
        #[weak]
        status,
        async move {
            let mut users = match session.fetch_contacts().await {
                Ok(users) => users,
                Err(e) => {
                    status.set_title(&e.message);
                    return;
                }
            };
            // Users picked earlier stay listed even if they are no longer
            // contacts, so they can be removed.
            let extra: Vec<i64> = selected
                .borrow()
                .iter()
                .copied()
                .filter(|id| users.iter().all(|user| user.id() != *id))
                .collect();
            users.extend(extra.into_iter().map(|id| session.user_or_fetch(id)));
            users.retain(|user| user.id() != me);

            for user in users {
                let user_id = user.id();
                let row = adw::ActionRow::builder()
                    .title(glib::markup_escape_text(&strings::user_display_name(
                        &user, true,
                    )))
                    .subtitle(user.username())
                    .build();
                let avatar = ui::Avatar::new();
                avatar.set_size(32);
                avatar.set_item(Some(user.upcast()));
                row.add_prefix(&avatar);
                let check = gtk::CheckButton::builder()
                    .active(selected.borrow().contains(&user_id))
                    .valign(gtk::Align::Center)
                    .build();
                check.connect_toggled(clone!(
                    #[strong]
                    selected,
                    #[strong]
                    on_change,
                    move |check| {
                        {
                            let mut selected = selected.borrow_mut();
                            selected.retain(|id| *id != user_id);
                            if check.is_active() {
                                selected.push(user_id);
                            }
                        }
                        on_change();
                    }
                ));
                row.add_suffix(&check);
                row.set_activatable_widget(Some(&check));
                list.append(&row);
            }
            let has_rows = list.first_child().is_some();
            list.set_visible(has_rows);
            status.set_visible(!has_rows);
            status.set_title(&gettext("No Contacts"));
        }
    ));

    page
}

/// The "Who Can See" rows, added to `group`. Returns the live choice; call
/// `on_change` to revalidate whatever depends on it.
fn privacy_rows(
    nav: &profile::Nav,
    group: &adw::PreferencesGroup,
    initial: StoryPrivacy,
    on_change: Rc<dyn Fn()>,
) -> Rc<RefCell<StoryPrivacy>> {
    let privacy = Rc::new(RefCell::new(initial));

    let labels: Vec<String> = StoryPrivacyKind::ALL.iter().map(|k| k.label()).collect();
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let kind_row = adw::ComboRow::builder()
        .title(gettext("Who Can See"))
        .model(&gtk::StringList::new(&labels))
        .build();
    let kind_index = |kind: StoryPrivacyKind| {
        StoryPrivacyKind::ALL
            .iter()
            .position(|other| *other == kind)
            .unwrap_or(0) as u32
    };
    kind_row.set_selected(kind_index(privacy.borrow().kind));
    group.add(&kind_row);

    let users_row = adw::ActionRow::builder().activatable(true).build();
    users_row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    group.add(&users_row);

    let refresh = Rc::new(clone!(
        #[weak]
        users_row,
        #[strong]
        privacy,
        move || {
            let privacy = privacy.borrow();
            match privacy.kind.user_list_title() {
                Some(title) => {
                    users_row.set_title(&title);
                    users_row.set_subtitle(&user_count_label(privacy.user_ids.len()));
                    users_row.set_visible(true);
                }
                None => users_row.set_visible(false),
            }
        }
    ));
    refresh();

    kind_row.connect_selected_notify(clone!(
        #[strong]
        privacy,
        #[strong]
        refresh,
        #[strong]
        on_change,
        move |row| {
            let kind = StoryPrivacyKind::ALL
                .get(row.selected() as usize)
                .copied()
                .unwrap_or_default();
            let updated = privacy.borrow().with_kind(kind);
            privacy.replace(updated);
            refresh();
            on_change();
        }
    ));

    users_row.connect_activated(clone!(
        #[strong]
        nav,
        #[strong]
        privacy,
        #[strong]
        refresh,
        #[strong]
        on_change,
        move |row| {
            // The page edits a copy of the list and writes it back on every
            // toggle, so the choice is always current.
            let selected = Rc::new(RefCell::new(privacy.borrow().user_ids.clone()));
            let changed: Rc<dyn Fn()> = Rc::new(clone!(
                #[strong]
                privacy,
                #[strong]
                selected,
                #[strong]
                refresh,
                #[strong]
                on_change,
                move || {
                    privacy.borrow_mut().user_ids = selected.borrow().clone();
                    refresh();
                    on_change();
                }
            ));
            nav.push(&user_list_page(&nav, &row.title(), selected, changed));
        }
    ));

    privacy
}

/// Checks `canPostStory` for the current user; shows the reason and
/// resolves to `false` when posting is not allowed.
async fn check_can_post(parent: &ui::Session, session: &model::ClientStateSession) -> bool {
    // Stories of the current user are posted on behalf of Saved Messages.
    let chat_id = session.me_().id();
    let reason = match tdlib::functions::can_post_story(chat_id, session.client_().id()).await {
        Ok(result) => model::story::can_post_story_error(&result),
        Err(e) => Some(e.message),
    };
    match reason {
        None => true,
        Some(reason) => {
            let dialog = adw::AlertDialog::builder()
                .heading(gettext("Cannot Post a Story"))
                .body(reason)
                .build();
            dialog.add_response("close", &gettext("_Close"));
            dialog.present(Some(parent));
            false
        }
    }
}

/// Lets the user pick a photo or a video; resolves to its path and kind.
async fn choose_media(parent: &ui::Session) -> Option<(String, MediaKind)> {
    let window = parent.root().and_downcast::<gtk::Window>()?;
    let filter = gtk::FileFilter::new();
    filter.set_name(Some(&gettext("Photos and Videos")));
    for mime in ["image/png", "image/jpeg", "image/webp", "video/mp4", "video/quicktime"] {
        filter.add_mime_type(mime);
    }
    let filters = gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&filter);
    let dialog = gtk::FileDialog::builder()
        .title(gettext("Choose a Photo or a Video"))
        .filters(&filters)
        .modal(true)
        .build();
    let file = dialog.open_future(Some(&window)).await.ok()?;
    let path = file.path()?.to_str()?.to_owned();

    let (content_type, _) = gio::content_type_guess(Some(&path), None::<&[u8]>);
    let mime = gio::content_type_get_mime_type(&content_type).unwrap_or_default();
    match media_kind(&mime) {
        Some(kind) => Some((path, kind)),
        None => {
            utils::show_toast(parent, gettext("Only photos and videos can be posted"));
            None
        }
    }
}

/// The duration of a local video in seconds, as GStreamer reports it; `None`
/// when it cannot be read within a few seconds.
async fn probe_video_duration(path: &str) -> Option<f64> {
    let media = gtk::MediaFile::for_filename(path);
    // Nothing must be heard or shown while probing.
    media.set_muted(true);
    media.play();
    let mut duration = None;
    for _ in 0..40 {
        if media.error().is_some() {
            break;
        }
        if media.is_prepared() && media.duration() > 0 {
            duration = Some(media.duration() as f64 / 1_000_000.0);
            break;
        }
        glib::timeout_future(std::time::Duration::from_millis(100)).await;
    }
    utils::retire_media(&media);
    duration
}

/// The whole posting flow, started from "My Story": limits check, file
/// chooser, then a dialog with privacy, caption and active period.
pub(crate) fn present_post_story(parent: &ui::Session) {
    let Some(session) = parent.model() else {
        return;
    };
    let parent = parent.clone();
    utils::spawn(async move {
        if !check_can_post(&parent, &session).await {
            return;
        }
        let Some((path, kind)) = choose_media(&parent).await else {
            return;
        };
        let premium = is_premium(&session).await;
        present_details(&parent, &session, path, kind, premium);
    });
}

fn present_details(
    parent: &ui::Session,
    session: &model::ClientStateSession,
    path: String,
    kind: MediaKind,
    premium: bool,
) {
    let (dialog, nav) = profile::host_dialog(session, parent, 440, 600);
    let (page, header, prefs) = profile::prefs_page(&gettext("New Story"));

    let post = profile::header_action_button(&gettext("Post"));
    header.pack_end(&post);

    let file_group = profile::group(&prefs, "");
    let file_name = std::path::Path::new(&path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let file_row = adw::ActionRow::builder()
        .title(glib::markup_escape_text(&file_name))
        .subtitle(match kind {
            MediaKind::Photo => gettext("Photo"),
            MediaKind::Video => gettext("Video"),
        })
        .build();
    file_row.add_prefix(&gtk::Image::from_icon_name(match kind {
        MediaKind::Photo => "image-x-generic-symbolic",
        MediaKind::Video => "video-x-generic-symbolic",
    }));
    file_group.add(&file_row);
    let caption = adw::EntryRow::builder().title(gettext("Caption")).build();
    file_group.add(&caption);

    let privacy_group = profile::group(&prefs, &gettext("Privacy"));
    let (validate, on_change) = late_callback();
    let privacy = privacy_rows(&nav, &privacy_group, StoryPrivacy::default(), on_change);
    validate.replace(Some(Rc::new(clone!(
        #[weak]
        post,
        #[strong]
        privacy,
        move || post.set_sensitive(privacy.borrow().is_valid())
    ))));

    let options_group = profile::group(&prefs, &gettext("Options"));
    let periods = model::story::allowed_active_periods(premium);
    let labels: Vec<String> = periods.iter().map(|p| active_period_label(*p)).collect();
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let period_row = adw::ComboRow::builder()
        .title(gettext("Expires After"))
        .model(&gtk::StringList::new(&labels))
        .build();
    if !premium {
        period_row.set_subtitle(&gettext("Other periods need Telegram Premium"));
        period_row.set_sensitive(false);
    }
    period_row.set_selected(
        periods
            .iter()
            .position(|p| *p == model::story::DEFAULT_ACTIVE_PERIOD)
            .unwrap_or(0) as u32,
    );
    options_group.add(&period_row);
    let profile_row = adw::SwitchRow::builder()
        .title(gettext("Post to My Profile"))
        .subtitle(gettext("Keep the story on the profile after it expires"))
        .active(true)
        .build();
    options_group.add(&profile_row);
    let protect_row = adw::SwitchRow::builder()
        .title(gettext("Protect Content"))
        .subtitle(gettext("Forbid forwarding and screenshots"))
        .build();
    options_group.add(&protect_row);

    post.connect_clicked(clone!(
        #[strong]
        nav,
        #[strong]
        privacy,
        #[weak]
        caption,
        #[weak]
        period_row,
        #[weak]
        profile_row,
        #[weak]
        protect_row,
        move |post| {
            post.set_sensitive(false);
            let path = path.clone();
            let privacy = privacy.borrow().clone();
            let caption_text = caption.text().trim().to_owned();
            let active_period = periods
                .get(period_row.selected() as usize)
                .copied()
                .unwrap_or(model::story::DEFAULT_ACTIVE_PERIOD);
            let keep = profile_row.is_active();
            let protect = protect_row.is_active();
            let post = post.clone();
            let nav = nav.clone();
            utils::spawn(async move {
                let session = nav.session().clone();
                let input = tdlib::enums::InputFile::Local(tdlib::types::InputFileLocal {
                    path: path.clone(),
                });
                let content = match kind {
                    MediaKind::Photo => tdlib::enums::InputStoryContent::Photo(
                        tdlib::types::InputStoryContentPhoto {
                            photo: input,
                            added_sticker_file_ids: Vec::new(),
                        },
                    ),
                    MediaKind::Video => {
                        let duration = probe_video_duration(&path).await.unwrap_or(0.0);
                        if duration > MAX_VIDEO_DURATION {
                            nav.toast(&gettext("Story videos can be at most 60 seconds long"));
                            post.set_sensitive(true);
                            return;
                        }
                        tdlib::enums::InputStoryContent::Video(
                            tdlib::types::InputStoryContentVideo {
                                video: input,
                                added_sticker_file_ids: Vec::new(),
                                duration,
                                cover_frame_timestamp: 0.0,
                                is_animation: false,
                            },
                        )
                    }
                };
                let caption = (!caption_text.is_empty()).then(|| tdlib::types::FormattedText {
                    text: caption_text,
                    entities: Vec::new(),
                });
                let result = tdlib::functions::post_story(
                    session.me_().id(),
                    content,
                    None,
                    caption,
                    privacy.to_td(),
                    Vec::new(),
                    active_period,
                    None,
                    keep,
                    protect,
                    session.client_().id(),
                )
                .await;
                match result {
                    Ok(tdlib::enums::Story::Story(story)) => {
                        // The temporary story: it shows up in "My Story"
                        // while it uploads.
                        session.story_store().cache_story(story);
                        nav.close();
                    }
                    Err(e) => {
                        log::warn!("Failed to post a story: {e:?}");
                        nav.error(&e);
                        post.set_sensitive(true);
                    }
                }
            });
        }
    ));

    nav.push(&page);
    dialog.present(Some(parent));
}

/// Asks for a new caption and applies it with `editStory`.
pub(crate) async fn edit_caption(
    parent: &impl IsA<gtk::Widget>,
    session: &model::ClientStateSession,
    story: &tdlib::types::Story,
) -> Result<(), tdlib::types::Error> {
    let entry = gtk::Entry::builder()
        .text(story.caption.text.as_str())
        .activates_default(true)
        .build();
    let dialog = adw::AlertDialog::builder()
        .heading(gettext("Edit Caption"))
        .extra_child(&entry)
        .build();
    dialog.add_responses(&[("cancel", &gettext("_Cancel")), ("save", &gettext("_Save"))]);
    dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("save"));
    dialog.set_close_response("cancel");
    if dialog.choose_future(Some(parent)).await != "save" {
        return Ok(());
    }
    let text = entry.text().trim().to_owned();
    if text == story.caption.text {
        return Ok(());
    }
    tdlib::functions::edit_story(
        story.poster_chat_id,
        story.id,
        None,
        None,
        // Plain text: the entities of the old caption no longer apply.
        Some(tdlib::types::FormattedText {
            text,
            entities: Vec::new(),
        }),
        session.client_().id(),
    )
    .await
}

/// A dialog to change who can see an own story
/// (`setStoryPrivacySettings`).
pub(crate) fn privacy_dialog(
    session: &model::ClientStateSession,
    story: &tdlib::types::Story,
) -> adw::Dialog {
    let view = adw::NavigationView::new();
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&view));
    let dialog = adw::Dialog::builder()
        .child(&toasts)
        .content_width(420)
        .content_height(520)
        .build();
    let nav = profile::Nav::new(session, &view, &toasts, None);

    let (page, header, prefs) = profile::prefs_page(&gettext("Who Can See"));
    let save = profile::header_action_button(&gettext("Save"));
    header.pack_end(&save);
    let group = profile::group(&prefs, "");

    let (validate, on_change) = late_callback();
    let privacy = privacy_rows(
        &nav,
        &group,
        StoryPrivacy::from_td(&story.privacy_settings),
        on_change,
    );
    validate.replace(Some(Rc::new(clone!(
        #[weak]
        save,
        #[strong]
        privacy,
        move || save.set_sensitive(privacy.borrow().is_valid())
    ))));

    let story_id = story.id;
    save.connect_clicked(clone!(
        #[strong]
        nav,
        #[strong]
        privacy,
        move |save| {
            save.set_sensitive(false);
            let settings = privacy.borrow().to_td();
            let nav = nav.clone();
            let save = save.clone();
            utils::spawn(async move {
                match tdlib::functions::set_story_privacy_settings(
                    story_id,
                    settings,
                    nav.client_id(),
                )
                .await
                {
                    Ok(()) => nav.close(),
                    Err(e) => {
                        nav.error(&e);
                        save.set_sensitive(true);
                    }
                }
            });
        }
    ));

    nav.push(&page);
    dialog
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_from_mime_type() {
        assert_eq!(media_kind("image/jpeg"), Some(MediaKind::Photo));
        assert_eq!(media_kind("image/png"), Some(MediaKind::Photo));
        assert_eq!(media_kind("video/mp4"), Some(MediaKind::Video));
        assert_eq!(media_kind("video/quicktime"), Some(MediaKind::Video));
        assert_eq!(media_kind("application/pdf"), None);
        assert_eq!(media_kind(""), None);
    }
}
