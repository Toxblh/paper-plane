use std::path::PathBuf;

use crate::APPLICATION_OPTS;
use crate::TEMP_DIR;

/// Returns the Strizh data directory (e.g. /home/bob/.local/share/strizh).
pub(crate) fn data_dir() -> &'static PathBuf {
    &APPLICATION_OPTS.get().unwrap().data_dir
}

/// Returns the Strizh temp directory (e.g. /tmp/strizh2-0).
pub(crate) fn temp_dir() -> Option<&'static PathBuf> {
    TEMP_DIR.get()
}
