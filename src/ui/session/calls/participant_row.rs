//! A row of the participants panel of a group call.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use super::sender_name;
use super::sender_object;
use crate::model;
use crate::model::calls::GroupCall;
use crate::model::calls::GroupCallParticipant;
use crate::ui;
use crate::utils;

/// TDLib's `volume_level` is in hundredths of a percent: 10000 is 100%.
const VOLUME_UNIT: f64 = 100.0;
/// How long the volume slider has to rest before the value is sent.
const VOLUME_SETTLE: std::time::Duration = std::time::Duration::from_millis(300);

/// The status line of a participant.
fn status_text(participant: &GroupCallParticipant) -> String {
    if participant.is_placeholder() {
        gettext("invited")
    } else if participant.is_speaking() {
        gettext("speaking")
    } else if participant.is_hand_raised() {
        gettext("wants to speak")
    } else if participant.is_muted_for_current_user() {
        gettext("muted for you")
    } else if participant.is_muted_for_all_users() && !participant.can_unmute_self() {
        gettext("muted")
    } else if !participant.bio().is_empty() {
        participant.bio()
    } else {
        gettext("listening")
    }
}

/// Builds the row. It follows the participant until it is destroyed.
pub(super) fn build(
    session: &model::ClientStateSession,
    group_call: &GroupCall,
    participant: &GroupCallParticipant,
) -> gtk::Widget {
    let sender_id = participant.sender_id();
    let row = adw::ActionRow::builder()
        .title(glib::markup_escape_text(&sender_name(session, sender_id)))
        .build();

    let avatar = ui::Avatar::new();
    avatar.set_size(40);
    avatar.set_item(sender_object(session, sender_id));
    row.add_prefix(&avatar);

    let hand = gtk::Label::new(Some("✋"));
    hand.set_tooltip_text(Some(&gettext("Raised hand")));
    row.add_suffix(&hand);
    let video = gtk::Image::from_icon_name("camera-video-symbolic");
    row.add_suffix(&video);
    let microphone = gtk::Image::new();
    row.add_suffix(&microphone);

    let menu_button = gtk::MenuButton::builder()
        .icon_name("view-more-symbolic")
        .tooltip_text(gettext("Participant Actions"))
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .build();
    // The popover is built when it is first opened: most rows never need it.
    menu_button.set_create_popup_func(clone!(
        #[weak]
        session,
        #[weak]
        group_call,
        #[weak]
        participant,
        move |button| button.set_popover(Some(&actions_popover(&session, &group_call, &participant)))
    ));
    row.add_suffix(&menu_button);

    let update = clone!(
        #[weak]
        row,
        #[weak]
        hand,
        #[weak]
        video,
        #[weak]
        microphone,
        #[weak]
        menu_button,
        move |participant: &GroupCallParticipant| {
            row.set_subtitle(&glib::markup_escape_text(&status_text(participant)));
            if participant.is_speaking() {
                row.add_css_class("call-speaking");
            } else {
                row.remove_css_class("call-speaking");
            }
            hand.set_visible(participant.is_hand_raised());
            video.set_visible(participant.has_video());
            let muted =
                participant.is_muted_for_all_users() || participant.is_muted_for_current_user();
            microphone.set_icon_name(Some(if muted {
                "microphone-sensitivity-muted-symbolic"
            } else {
                "microphone-sensitivity-high-symbolic"
            }));
            microphone.set_visible(!participant.is_placeholder());
            menu_button.set_visible(!participant.is_placeholder());
        }
    );
    update(participant);

    let handler = participant.connect_notify_local(None, move |participant, pspec| {
        // The level changes many times a second and shows nowhere in the row.
        if pspec.name() != "audio-level" {
            update(participant);
        }
    });
    let handler = RefCell::new(Some(handler));
    row.connect_destroy(clone!(
        #[weak]
        participant,
        move |_| {
            if let Some(handler) = handler.take() {
                participant.disconnect(handler);
            }
        }
    ));

    row.upcast()
}

fn actions_popover(
    session: &model::ClientStateSession,
    group_call: &GroupCall,
    participant: &GroupCallParticipant,
) -> gtk::Popover {
    let popover = gtk::Popover::new();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
    popover.set_child(Some(&content));
    let Some(td) = participant.td() else {
        return popover;
    };
    let client_id = session.client_().id();
    let group_call_id = group_call.id();

    // The volume, for everybody but oneself.
    if !td.is_current_user {
        let label = gtk::Label::new(Some(&gettext("Volume")));
        label.set_xalign(0.0);
        label.add_css_class("caption");
        content.append(&label);
        let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 1.0, 200.0, 1.0);
        scale.set_width_request(200);
        scale.set_value(td.volume_level as f64 / VOLUME_UNIT);
        scale.add_mark(100.0, gtk::PositionType::Bottom, None);
        // Sent once the slider rests, not for every step in between.
        let pending: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
        scale.connect_value_changed(clone!(
            #[weak]
            participant,
            move |scale| {
                if let Some(source) = pending.take() {
                    source.remove();
                }
                let source = glib::timeout_add_local_once(
                    VOLUME_SETTLE,
                    clone!(
                        #[weak]
                        scale,
                        #[weak]
                        participant,
                        #[strong]
                        pending,
                        move || {
                            pending.take();
                            send_volume(&scale, &participant, group_call_id, client_id);
                        }
                    ),
                );
                pending.replace(Some(source));
            }
        ));
        content.append(&scale);
    }

    // Each entry: the label and whether it mutes.
    let mut mute_actions: Vec<(String, bool)> = Vec::new();
    if td.is_current_user {
        if td.is_muted_for_all_users && td.can_unmute_self {
            mute_actions.push((gettext("Unmute"), false));
        } else if !td.is_muted_for_all_users {
            mute_actions.push((gettext("Mute"), true));
        }
    } else {
        if td.can_be_muted_for_all_users {
            mute_actions.push((gettext("Mute for Everyone"), true));
        } else if td.can_be_muted_for_current_user {
            mute_actions.push((gettext("Mute for Me"), true));
        }
        if td.can_be_unmuted_for_all_users {
            mute_actions.push((gettext("Allow to Speak"), false));
        } else if td.can_be_unmuted_for_current_user {
            mute_actions.push((gettext("Unmute for Me"), false));
        }
    }
    for (label, is_muted) in mute_actions {
        let button = flat_button(&label);
        button.connect_clicked(clone!(
            #[weak]
            popover,
            #[weak]
            participant,
            move |button| {
                popover.popdown();
                let sender = participant.message_sender();
                let anchor = button.clone();
                utils::spawn(async move {
                    if let Err(e) = tdlib::functions::toggle_group_call_participant_is_muted(
                        group_call_id,
                        sender,
                        is_muted,
                        client_id,
                    )
                    .await
                    {
                        utils::show_toast(&anchor, e.message);
                    }
                });
            }
        ));
        content.append(&button);
    }

    // Only the own hand can be raised; a manager can lower another's.
    if td.is_hand_raised && (td.is_current_user || group_call.can_be_managed()) {
        let button = flat_button(&gettext("Lower Hand"));
        button.connect_clicked(clone!(
            #[weak]
            popover,
            #[weak]
            participant,
            move |button| {
                popover.popdown();
                let sender = participant.message_sender();
                let anchor = button.clone();
                utils::spawn(async move {
                    if let Err(e) = tdlib::functions::toggle_group_call_participant_is_hand_raised(
                        group_call_id,
                        sender,
                        false,
                        client_id,
                    )
                    .await
                    {
                        utils::show_toast(&anchor, e.message);
                    }
                });
            }
        ));
        content.append(&button);
    }

    popover
}

fn send_volume(
    scale: &gtk::Scale,
    participant: &GroupCallParticipant,
    group_call_id: i32,
    client_id: i32,
) {
    let volume_level = (scale.value() * VOLUME_UNIT).round().clamp(1.0, 20000.0) as i32;
    if volume_level == participant.volume_level() {
        return;
    }
    let sender = participant.message_sender();
    let anchor = scale.clone();
    utils::spawn(async move {
        if let Err(e) = tdlib::functions::set_group_call_participant_volume_level(
            group_call_id,
            sender,
            volume_level,
            client_id,
        )
        .await
        {
            utils::show_toast(&anchor, e.message);
        }
    });
}

fn flat_button(label: &str) -> gtk::Button {
    let button = gtk::Button::with_label(label);
    button.add_css_class("flat");
    if let Some(child) = button.child().and_downcast::<gtk::Label>() {
        child.set_xalign(0.0);
    }
    button
}
