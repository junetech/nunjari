//! Draws a Markdown document. Only the blocks near the window are built, so that selecting text
//! stays quick and few formulas are drawn at once.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Component, Path};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rune::{El, Image, ImageCache, ImageError, ImageId, ScrollAnchor, ScrollSpec, Tx, col};
use rune_kit::{Kit, Markdown};

use crate::app::{App, Wake, document_key};
use crate::document::Text;
use crate::look::scroll_bar;
use crate::session::Place;
use crate::source::{self, Loaded, Location};

/// The name that Rune gives the list of blocks. A short document has none.
const BLOCKS: &str = "vblocks";

pub struct Rendered {
    /// The tab it is in.
    id: u64,
    /// The key of the scrolled element.
    key: String,
    folder: Location,
    images: Rc<ImageCache>,
    /// The cache forgets an image that nothing holds.
    held: Rc<RefCell<HashMap<ImageId, Image>>>,
    /// An image has finished loading.
    image_ready: Arc<AtomicBool>,
    scroll: f32,
    /// The block at the top of the window. A long document that comes back to the screen is
    /// scrolled to it, because the heights of the blocks above are not known at first.
    top: Option<ScrollAnchor>,
    /// Set until the blocks exist again and the document has been scrolled to `top`.
    returning: bool,
}

/// What a link in a document leads to.
#[derive(Debug, PartialEq)]
pub enum Target {
    Web,
    File(Location),
    /// Anything else, which is not opened: it could start another program.
    Refused,
}

impl Rendered {
    pub fn new(at: &Location, id: u64, wake: Wake, place: &Place) -> Self {
        let image_ready = Arc::new(AtomicBool::new(false));
        let ready = image_ready.clone();
        let (scroll, top) = match place {
            Place::Rendered { scroll, top } => {
                let top = top.as_ref();
                (*scroll, top.map(|t| ScrollAnchor::new(t.0.as_str(), t.1)))
            }
            _ => (0.0, None),
        };
        Rendered {
            id,
            key: format!("{}-rendered", document_key(id)),
            folder: at.parent(),
            images: Rc::new(ImageCache::new(Arc::new(move || {
                ready.store(true, Ordering::Release);
                wake();
            }))),
            held: Rc::default(),
            image_ready,
            scroll,
            top,
            returning: false,
        }
    }

    /// Whether an image has arrived since the last call.
    pub fn poll(&self) -> bool {
        self.image_ready.swap(false, Ordering::AcqRel)
    }

    pub fn place(&self) -> Place {
        let top = self.top.as_ref();
        Place::Rendered {
            scroll: self.scroll,
            top: top.map(|t| (t.key.clone(), t.local_offset)),
        }
    }

    /// Remembers the place, and frees the images while something else is on screen.
    pub fn hide(&self, tx: &mut Tx) {
        self.held.borrow_mut().clear();
        self.read_top(tx);
    }

    fn read_top(&self, tx: &mut Tx) {
        let id = self.id;
        tx.read_anchors(self.blocks(), 1, move |s: &mut App, anchors, tx| {
            if let Some(r) = s.text_in(id).and_then(|t| t.markdown()) {
                r.top = anchors.into_iter().next();
            }
            // Nothing drawn by the view changed.
            tx.live_only();
        });
    }

    /// Names the elements of the document in the tab anew.
    pub fn rename(&mut self, document: &str) {
        self.key = format!("{document}-rendered");
    }

    /// Names the list of blocks. Another document beside this one has one too.
    fn blocks(&self) -> String {
        format!("{}/{BLOCKS}", self.key)
    }

    /// Scrolls to a block, whose key another document may have too.
    fn go_to(&self, block: &ScrollAnchor, tx: &mut Tx) {
        let key = format!("{}/{}", self.blocks(), block.key);
        tx.scroll_to_anchor(ScrollAnchor::new(key, block.local_offset));
    }

    pub fn show(&mut self, tx: &mut Tx) {
        tx.scroll_to_y(self.key.as_str(), self.scroll);
        self.returning = self.top.is_some();
    }

    /// Keeps the text at the top of the window there while all text gets `ratio` times as large.
    pub fn resized(&mut self, ratio: f32, tx: &mut Tx) {
        if let Some(top) = &mut self.top {
            top.local_offset *= f64::from(ratio);
        }
        match &self.top {
            Some(top) => self.go_to(top, tx),
            None => tx.scroll_to_y(self.key.as_str(), self.scroll * ratio),
        }
    }

    fn scrolled(&mut self, y: f32, tx: &mut Tx) {
        self.scroll = y;
        if std::mem::take(&mut self.returning)
            && let Some(top) = &self.top
        {
            self.go_to(top, tx);
            return;
        }
        self.read_top(tx);
        // Nothing drawn by the view changed.
        tx.live_only();
    }

    pub fn target(&self, link: &str) -> Target {
        target(&self.folder, link)
    }

    pub fn view(&self, text: &Text, k: &Kit) -> El {
        let id = self.id;
        let (images, held) = (self.images.clone(), self.held.clone());
        let folder = self.folder.clone();
        let document = Markdown::new(text.body.as_str())
            .windowed(true)
            .selectable(true)
            .html_as_text(true)
            // Long inline code in a table would be cut off otherwise.
            .wrap_anywhere(true)
            .images(move |source| match target(&folder, source) {
                Target::File(at) => Some(load(&images, &mut held.borrow_mut(), at)),
                // Images from the web are not fetched.
                _ => None,
            })
            .on_link_tx(move |s: &mut App, link, tx| s.follow(id, link, tx))
            .build(k);
        let viewport = col()
            .key(self.key.as_str())
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .on_scroll_offset_state(move |s: &mut App, at, tx: &mut Tx| {
                if let Some(r) = s.text_in(id).and_then(|t| t.rendered()) {
                    r.scrolled(at.offset[1], tx);
                }
            })
            .child(col().w_full().padding(24.0).child(document));
        scroll_bar(viewport, k)
    }
}

/// Reads and decodes on the cache's own thread. A changed file has another key, but one on a
/// server is read again only after its document has left the screen.
fn load(images: &ImageCache, held: &mut HashMap<ImageId, Image>, at: Location) -> Image {
    let stamp = match &at {
        Location::Local(path) => source::stamp(path).ok(),
        Location::Remote { .. } => None,
    };
    let mut key = ImageId::default();
    for (i, part) in key.as_chunks_mut::<8>().0.iter_mut().enumerate() {
        let mut hasher = DefaultHasher::new();
        (i, &at, stamp).hash(&mut hasher);
        *part = hasher.finish().to_le_bytes();
    }
    let image = || {
        images.fetch_keyed(key, move |most| {
            match source::load(&at, None, Some(most as u64)).map_err(ImageError)? {
                Loaded::Data(_, data) => Ok(data.into()),
                Loaded::Large(_) => Err(ImageError("Image exceeds the size limit.".to_owned())),
                Loaded::Same => Err(ImageError("No new image data.".to_owned())),
            }
        })
    };
    held.entry(key).or_insert_with(image).clone()
}

fn target(folder: &Location, link: &str) -> Target {
    let lower = link.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        return Target::Web;
    }
    let path = decode(link.split(['#', '?']).next().unwrap_or_default());
    // Only paths relative to the document: `\\server\share` would contact another computer, and
    // a colon marks a drive or another scheme.
    let relative = Path::new(&path).components().all(|c| {
        matches!(
            c,
            Component::Normal(_) | Component::CurDir | Component::ParentDir
        )
    });
    if path.is_empty() || path.contains(':') || !relative {
        return Target::Refused;
    }
    Target::File(folder.join(&path).normal())
}

/// Replaces `%20` and the like. A text that does not decode to UTF-8 stays as it is.
fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let code = (bytes[i] == b'%')
            .then(|| text.get(i + 1..i + 3))
            .flatten()
            .filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(code.unwrap_or(bytes[i]));
        i += if code.is_some() { 3 } else { 1 };
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_relative_files_and_web_pages_only() {
        let folder = &Location::parse(r"C:\논문\절".as_ref(), None);
        let file = |p: &str| Target::File(Location::parse(p.as_ref(), None));
        assert_eq!(target(folder, "a%20b.md#절"), file(r"C:\논문\절\a b.md"));
        assert_eq!(target(folder, "../그림/a.png"), file(r"C:\논문\그림\a.png"));
        assert_eq!(target(folder, "%EA%B0%80.md"), file(r"C:\논문\절\가.md"));
        let server = Location::parse("server:/논문/절".as_ref(), None);
        assert_eq!(
            target(&server, "../그림/a.png"),
            file("server:/논문/그림/a.png")
        );
        assert_eq!(target(folder, "HTTPS://example.com"), Target::Web);
        for link in [
            "",
            "#절",
            "file:///C:/a.exe",
            "mailto:a@b.c",
            r"\\server\share\a.md",
            "//server/share/a.md",
            "%5C%5Cserver/share/a.md",
            "/a.md",
            r"C:\a.md",
            "a.md:stream",
        ] {
            assert_eq!(target(folder, link), Target::Refused, "{link}");
        }
    }

    #[test]
    fn decodes_percent_signs() {
        assert_eq!(decode("100%"), "100%");
        assert_eq!(decode("%zz%2"), "%zz%2");
        assert_eq!(decode("%FF"), "%FF");
        assert_eq!(decode("%가나"), "%가나");
    }
}
