//! Location picker: a map with a pin fixed at its centre; the user moves the
//! map under the pin and sends the centre → `inputMessageLocation`.

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use shumate::prelude::*;

use crate::ui;

/// Zoom the map opens at: the whole world, as there is no position source
/// to start from.
const WORLD_ZOOM: f64 = 2.0;

pub(crate) fn present(
    parent: &impl IsA<gtk::Widget>,
    on_send: impl Fn(tdlib::enums::InputMessageContent) + 'static,
) {
    let map: ui::Map = glib::Object::new();
    map.set_interactive(true);
    map.set_vexpand(true);

    // The marker rides the viewport centre, so it works as a fixed pin.
    let viewport = map.viewport();
    viewport.set_zoom_level(WORLD_ZOOM);
    map.set_marker_position(viewport.latitude(), viewport.longitude());
    let follow = clone!(
        #[weak]
        map,
        move |viewport: &shumate::Viewport| {
            map.set_marker_position(viewport.latitude(), viewport.longitude());
        }
    );
    viewport.connect_latitude_notify(follow.clone());
    viewport.connect_longitude_notify(follow);

    let cancel = gtk::Button::with_mnemonic(&gettext("_Cancel"));
    let send = gtk::Button::builder()
        .label(gettext("_Send"))
        .use_underline(true)
        .css_classes(["suggested-action"])
        .build();
    let header = adw::HeaderBar::builder()
        .show_start_title_buttons(false)
        .show_end_title_buttons(false)
        .centering_policy(adw::CenteringPolicy::Loose)
        .build();
    header.pack_start(&cancel);
    header.pack_end(&send);

    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&map));

    let dialog = adw::Dialog::builder()
        .title(gettext("Send Location"))
        .content_width(640)
        .content_height(520)
        .child(&view)
        .build();

    cancel.connect_clicked(clone!(
        #[weak]
        dialog,
        move |_| {
            dialog.close();
        }
    ));
    send.connect_clicked(clone!(
        #[weak]
        dialog,
        #[weak]
        map,
        move |_| {
            let (latitude, longitude) = map.marker_location();
            on_send(tdlib::enums::InputMessageContent::InputMessageLocation(
                tdlib::types::InputMessageLocation {
                    location: tdlib::types::Location {
                        latitude,
                        longitude,
                        horizontal_accuracy: 0.0,
                    },
                },
            ));
            dialog.close();
        }
    ));

    dialog.present(Some(parent));
}
