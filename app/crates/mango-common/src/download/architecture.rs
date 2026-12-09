//! The architecture a GGUF says it has (`general.architecture`), read from the start of the file before the file is
//! downloaded, and compared with the ones the engine loads (`architectures` in `mango-engines.json`).

use super::hugging_face::file_start;
use crate::Paths;
use anyhow::Result;
use std::time::{Duration, Instant};

/// How much of the start of the file is asked for: the key is the first one of the files the converters write, and a few
/// long texts before it still fit.
const START: usize = 64 * 1024;
const WAIT: Duration = Duration::from_secs(20);

/// Size in bytes of the GGUF scalar types (0 = u8 ... 12 = f64); 0 = not scalar.
const SCALAR_SIZE: [usize; 13] = [1, 1, 2, 2, 4, 4, 4, 1, 0, 0, 8, 8, 8];
const T_STRING: u32 = 8;
const T_ARRAY: u32 = 9;

/// A file whose architecture the engine does not load: the download of the model stops before the first byte.
#[derive(Debug)]
pub struct UnknownArchitecture {
    pub file: String,
    pub architecture: String,
    pub engine: String,
}

impl std::fmt::Display for UnknownArchitecture {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self { file, architecture, engine } = self;
        // The user reads the sentence `downloads.rs` makes from the fields; this one is for the logs.
        write!(out, "{file}: architecture {architecture} is not one that engine {engine} loads")
    }
}

impl std::error::Error for UnknownArchitecture {}

/// Fails, before any byte of the file is downloaded, if the file at `url` says an architecture that `known` (what `engine`
/// loads) lacks. The image encoder (`clip`) is read by the engine's own loader and always passes. What can't be decided (a
/// file that isn't a GGUF, a key past the start) goes on to the download; so does a server that can't give the start of
/// the file, with a line in `startup.log`.
pub(super) fn check(paths: &Paths, name: &str, url: &str, engine: &str, known: &[String]) -> Result<()> {
    match file_start(url, START, Instant::now() + WAIT) {
        Ok(start) => match architecture_in(&start) {
            Some(architecture) if architecture != "clip" && !known.contains(&architecture) => {
                Err(UnknownArchitecture { file: name.to_string(), architecture, engine: engine.to_string() }.into())
            }
            _ => Ok(()),
        },
        Err(e) => {
            crate::startup_log(paths, &format!("models: the architecture of {name} could not be read before the download, which goes on: {e:#}"));
            Ok(())
        }
    }
}

/// `general.architecture` from the start of a GGUF; `None` if the bytes are not a GGUF, or the key is not in them.
fn architecture_in(start: &[u8]) -> Option<String> {
    let mut r = Cursor { bytes: start, at: 0 };
    if r.take(4)? != b"GGUF" || r.u32()? < 2 {
        return None;
    }
    let (_tensors, entries) = (r.u64()?, r.u64()?);
    for _ in 0..entries {
        let key = r.string()?;
        let ty = r.u32()?;
        if key == b"general.architecture" && ty == T_STRING {
            return Some(String::from_utf8_lossy(r.string()?).into_owned());
        }
        r.skip_value(ty)?;
    }
    None
}

struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let part = self.bytes.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(part)
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    fn string(&mut self) -> Option<&'a [u8]> {
        let len = usize::try_from(self.u64()?).ok()?;
        self.take(len)
    }

    /// Past the value of type `ty`; `None` if it goes beyond the bytes or is of a type that does not exist.
    fn skip_value(&mut self, ty: u32) -> Option<()> {
        match ty {
            T_STRING => self.string().map(|_| ()),
            T_ARRAY => {
                let (element, n) = (self.u32()?, self.u64()?);
                match SCALAR_SIZE.get(element as usize) {
                    Some(&size) if size > 0 => self.take(usize::try_from(n).ok()?.checked_mul(size)?).map(|_| ()),
                    _ => (0..n).try_for_each(|_| self.skip_value(element)),
                }
            }
            _ => match SCALAR_SIZE.get(ty as usize) {
                Some(&size) if size > 0 => self.take(size).map(|_| ()),
                _ => None,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn string(w: &mut Vec<u8>, text: &str) {
        w.extend((text.len() as u64).to_le_bytes());
        w.extend(text.as_bytes());
    }

    /// A GGUF start with the entries `(key, type, value bytes)`.
    fn gguf(entries: &[(&str, u32, Vec<u8>)]) -> Vec<u8> {
        let mut w = b"GGUF".to_vec();
        w.extend(3u32.to_le_bytes());
        w.extend(0u64.to_le_bytes());
        w.extend((entries.len() as u64).to_le_bytes());
        for (key, ty, value) in entries {
            string(&mut w, key);
            w.extend(ty.to_le_bytes());
            w.extend(value);
        }
        w
    }

    fn text(t: &str) -> Vec<u8> {
        let mut v = Vec::new();
        string(&mut v, t);
        v
    }

    #[test]
    fn the_architecture_is_the_first_key_or_comes_after_other_values() {
        assert_eq!(architecture_in(&gguf(&[("general.architecture", T_STRING, text("qwen35"))])), Some("qwen35".into()));

        let tokens = [8u32.to_le_bytes().as_slice(), 2u64.to_le_bytes().as_slice(), &text("a"), &text("bb")].concat();
        let flags = [7u32.to_le_bytes().as_slice(), 3u64.to_le_bytes().as_slice(), &[1, 0, 1]].concat();
        let after = gguf(&[
            ("general.type", T_STRING, text("model")),
            ("x.layers", 4, 24u32.to_le_bytes().to_vec()),
            ("x.pattern", T_ARRAY, flags),
            ("x.scale", 6, 1.5f32.to_le_bytes().to_vec()),
            ("tokenizer.ggml.tokens", T_ARRAY, tokens),
            ("general.architecture", T_STRING, text("inkling2_loop")),
        ]);
        assert_eq!(architecture_in(&after), Some("inkling2_loop".into()));
    }

    #[test]
    fn what_the_start_does_not_say_is_not_guessed() {
        let whole = gguf(&[("general.type", T_STRING, text("model")), ("general.architecture", T_STRING, text("llama"))]);
        // cut anywhere before the end of the value: never an answer, never a panic
        for end in 0..whole.len() {
            assert_eq!(architecture_in(&whole[..end]), None, "{end}");
        }
        assert_eq!(architecture_in(&whole), Some("llama".into()));
        assert_eq!(architecture_in(b"not a gguf at all"), None);
        assert_eq!(architecture_in(&gguf(&[("general.name", T_STRING, text("x"))])), None, "a file that never says it");
        // the key with a value that is not a string, a type that does not exist, an array that claims more than the bytes hold
        assert_eq!(architecture_in(&gguf(&[("general.architecture", 4, 1u32.to_le_bytes().to_vec())])), None);
        assert_eq!(architecture_in(&gguf(&[("a", 99, Vec::new()), ("general.architecture", T_STRING, text("llama"))])), None);
        let huge = [4u32.to_le_bytes().as_slice(), u64::MAX.to_le_bytes().as_slice()].concat();
        assert_eq!(architecture_in(&gguf(&[("a", T_ARRAY, huge), ("general.architecture", T_STRING, text("llama"))])), None);
        let strings = [8u32.to_le_bytes().as_slice(), u64::MAX.to_le_bytes().as_slice()].concat();
        assert_eq!(architecture_in(&gguf(&[("a", T_ARRAY, strings)])), None);
    }
}
