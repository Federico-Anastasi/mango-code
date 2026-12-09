//! `<data>\measure-send.json`: which objects were sent and which wait for the network (`json_file`).

use crate::measure_send::Item;
use mango_common::tr;
use serde::{Deserialize, Serialize};

pub const FILE: &str = "measure-send.json";
/// The version of the file's shape: it changes with every change of a field's name, meaning or unit.
pub const VERSION: u32 = 1;

/// An object that has not left yet, with the key of its combination (`Item::key`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pending {
    pub key: String,
    pub item: Item,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SendFile {
    pub version: u32,
    /// The keys of the combinations that the server has: they are not sent again.
    pub sent: Vec<String>,
    /// What waits, oldest first.
    pub pending: Vec<Pending>,
    /// The combinations the server refused for good (a `400`): they are not offered again.
    #[serde(default)]
    pub refused: Vec<String>,
    /// When the last object went through, RFC 3339.
    pub last: Option<String>,
}

impl Default for SendFile {
    fn default() -> SendFile {
        SendFile { version: VERSION, sent: Vec::new(), pending: Vec::new(), refused: Vec::new(), last: None }
    }
}

impl SendFile {
    /// The combination has gone, waits to, or was refused: it is not to be offered.
    pub fn knows(&self, key: &str) -> bool {
        self.sent.iter().chain(&self.refused).any(|k| k == key) || self.pending.iter().any(|p| p.key == key)
    }
}

/// `measure-send.json` in memory, read once, written whole at every change: the one owner of the file.
pub type SendStore = crate::json_file::JsonFile<SendFile>;

impl crate::json_file::Kept for SendFile {
    const FILE: &'static str = FILE;
    const VERSION: u32 = VERSION;
    fn newer() -> String {
        tr!(
            "Le misure da inviare sono state scritte da una versione più nuova di Mango Code. Aggiorna l'app: il file non è stato toccato.",
            "The measures to send were written by a newer version of Mango Code. Update the app: the file was not touched."
        )
    }
    fn unreadable() -> String {
        tr!(
            "Le misure da inviare non si leggono. Il file non è stato toccato: toglilo per ripartire da zero.",
            "The measures to send cannot be read. The file was not touched: remove it to start from nothing."
        )
    }
    fn not_read() -> String {
        tr!("Non riesco a leggere le misure da inviare.", "I can't read the measures to send.")
    }
    fn not_saved() -> String {
        tr!("Non riesco a salvare le misure da inviare.", "I can't save the measures to send.")
    }
}
