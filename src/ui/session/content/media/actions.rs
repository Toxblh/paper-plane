//! File-level actions on a message's media ("Save as…", "Copy image",
//! "Open in…", "Show in folder"). Every action downloads the file first when
//! TDLib does not have it locally yet.

use gettextrs::gettext;
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;

use crate::model;
use crate::utils;

/// The primary downloadable file of a message together with a suggested file
/// name for exporting it. `None` for content without a file.
pub(crate) fn message_media_file(
    content: &tdlib::enums::MessageContent,
    message_id: i64,
) -> Option<(tdlib::types::File, String)> {
    use tdlib::enums::MessageContent::*;

    let named = |name: &str, fallback_stem: &str, fallback_ext: &str| {
        if name.is_empty() {
            format!("{fallback_stem}_{message_id}.{fallback_ext}")
        } else {
            name.to_owned()
        }
    };

    Some(match content {
        MessagePhoto(data) => (
            data.photo.sizes.last()?.photo.clone(),
            named("", "photo", "jpg"),
        ),
        MessageVideo(data) => (
            data.video.video.clone(),
            named(&data.video.file_name, "video", "mp4"),
        ),
        MessageAnimation(data) => (
            data.animation.animation.clone(),
            named(&data.animation.file_name, "animation", "mp4"),
        ),
        MessageDocument(data) => (
            data.document.document.clone(),
            named(&data.document.file_name, "file", "bin"),
        ),
        MessageAudio(data) => (
            data.audio.audio.clone(),
            named(&data.audio.file_name, "audio", "mp3"),
        ),
        MessageVoiceNote(data) => (data.voice_note.voice.clone(), named("", "voice", "ogg")),
        MessageVideoNote(data) => (data.video_note.video.clone(), named("", "round", "mp4")),
        _ => return None,
    })
}

/// Whether the message carries a still image that "Copy image" can put on the
/// clipboard.
pub(crate) fn has_copyable_image(content: &tdlib::enums::MessageContent) -> bool {
    match content {
        tdlib::enums::MessageContent::MessagePhoto(_) => true,
        tdlib::enums::MessageContent::MessageDocument(data) => {
            data.document.mime_type.starts_with("image/")
        }
        _ => false,
    }
}

/// The local path of `file`, downloading it first if needed.
async fn ensure_file_path(
    session: &model::ClientStateSession,
    file: tdlib::types::File,
) -> Option<String> {
    if file.local.is_downloading_completed && !file.local.path.is_empty() {
        return Some(file.local.path);
    }
    match session.download_file(file.id).await {
        Ok(file) if !file.local.path.is_empty() => Some(file.local.path),
        Ok(_) => None,
        Err(e) => {
            log::warn!("Failed to download a media file: {}", e.message);
            None
        }
    }
}

/// "Save as…": asks for a destination and copies the (downloaded) media there.
pub(crate) fn save_as(widget: &impl IsA<gtk::Widget>, message: &model::Message) {
    if let Some((file, name)) = message_media_file(&message.content().0, message.id()) {
        save_file_as(widget, &message.chat_().session_(), file, name);
    }
}

/// "Save as…" for a file that belongs to no message (a profile photo);
/// `name` is the suggested file name.
pub(crate) fn save_file_as(
    widget: &impl IsA<gtk::Widget>,
    session: &model::ClientStateSession,
    file: tdlib::types::File,
    name: String,
) {
    let widget = widget.clone().upcast::<gtk::Widget>();
    let session = session.clone();
    utils::spawn(async move {
        let dialog = gtk::FileDialog::builder()
            .title(gettext("Save As"))
            .initial_name(name)
            .modal(true)
            .build();
        let window = widget.root().and_downcast::<gtk::Window>();
        let Ok(destination) = dialog.save_future(window.as_ref()).await else {
            return;
        };
        let Some(path) = ensure_file_path(&session, file).await else {
            utils::show_toast(&widget, gettext("Could not download the file"));
            return;
        };
        let source = gio::File::for_path(path);
        match source
            .copy_future(
                &destination,
                gio::FileCopyFlags::OVERWRITE,
                glib::Priority::DEFAULT,
            )
            .0
            .await
        {
            Ok(()) => utils::show_toast(&widget, gettext("File saved")),
            Err(e) => {
                log::warn!("Failed to save a media file: {e}");
                utils::show_toast(&widget, gettext("Could not save the file"));
            }
        }
    });
}

/// "Copy image": decodes the photo and puts the texture on the clipboard.
pub(crate) fn copy_image(widget: &impl IsA<gtk::Widget>, message: &model::Message) {
    match message_media_file(&message.content().0, message.id()) {
        Some((file, _)) => copy_file_image(widget, &message.chat_().session_(), file),
        None => utils::show_toast(widget, gettext("Could not download the image")),
    }
}

/// "Copy image" for a picture file that belongs to no message.
pub(crate) fn copy_file_image(
    widget: &impl IsA<gtk::Widget>,
    session: &model::ClientStateSession,
    file: tdlib::types::File,
) {
    let widget = widget.clone().upcast::<gtk::Widget>();
    let session = session.clone();
    utils::spawn(async move {
        let Some(path) = ensure_file_path(&session, file).await else {
            utils::show_toast(&widget, gettext("Could not download the image"));
            return;
        };
        match gio::spawn_blocking(move || utils::decode_image_from_path(&path)).await {
            Ok(Ok(texture)) => {
                widget
                    .clipboard()
                    .set_texture(texture.upcast_ref::<gdk::Texture>());
                utils::show_toast(&widget, gettext("Image copied"));
            }
            _ => utils::show_toast(&widget, gettext("Could not copy the image")),
        }
    });
}

/// "Open in…": hands the downloaded file to the default application.
pub(crate) fn open_external(widget: &impl IsA<gtk::Widget>, message: &model::Message) {
    launch(widget, message, false);
}

/// "Open in…" for a file that belongs to no message.
pub(crate) fn open_file_external(
    widget: &impl IsA<gtk::Widget>,
    session: &model::ClientStateSession,
    file: tdlib::types::File,
) {
    launch_file(widget, session, Some(file), false);
}

/// "Show in folder": reveals the downloaded file in the file manager.
pub(crate) fn show_in_folder(widget: &impl IsA<gtk::Widget>, message: &model::Message) {
    launch(widget, message, true);
}

fn launch(widget: &impl IsA<gtk::Widget>, message: &model::Message, containing_folder: bool) {
    let file = message_media_file(&message.content().0, message.id()).map(|(file, _)| file);
    launch_file(widget, &message.chat_().session_(), file, containing_folder);
}

fn launch_file(
    widget: &impl IsA<gtk::Widget>,
    session: &model::ClientStateSession,
    file: Option<tdlib::types::File>,
    containing_folder: bool,
) {
    let widget = widget.clone().upcast::<gtk::Widget>();
    let session = session.clone();
    utils::spawn(async move {
        let path = match file {
            Some(file) => ensure_file_path(&session, file).await,
            None => None,
        };
        let Some(path) = path else {
            utils::show_toast(&widget, gettext("Could not download the file"));
            return;
        };
        let launcher = gtk::FileLauncher::new(Some(&gio::File::for_path(path)));
        let window = widget.root().and_downcast::<gtk::Window>();
        let result = if containing_folder {
            launcher
                .open_containing_folder_future(window.as_ref())
                .await
        } else {
            launcher.launch_future(window.as_ref()).await
        };
        if let Err(e) = result {
            log::warn!("Failed to open a media file: {e}");
        }
    });
}
