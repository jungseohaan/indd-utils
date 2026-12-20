//! The composed text of text frames: which stretch of its story each frame
//! column holds, as InDesign last composed it. IDML has no place for it
//! (`docs/format/objects.md`, text composition).

use super::ids::{chunk, class};
use super::reader::{Reader, uid_or_none};
use crate::Error;

/// Chunk 0x2DD of a frame list: the composed length of each column.
const FRAME_LIST_COMPOSITION: u32 = 0x2DD;
/// Chunk 0xB320 of a text path column (class 0xB318): u32 text path,
/// u32 multi-column frame.
const TEXT_PATH_COLUMN_OWNER: u32 = 0xB320;
/// Flag of a column record that has text (16 more bytes follow).
const COMPOSED: u16 = 0x20;
/// Flags of a column record with text wrap items after the 16 bytes: one
/// item, two items, or (both flags) a u32 count and that many items.
const WRAP_ONE: u16 = 0x80;
const WRAP_TWO: u16 = 0x100;

/// The columns of a story's frames, in thread order, with the story text
/// each holds: (start, length) in characters of the story text (a
/// surrogate pair is one character), cell and footnote text left out.
#[derive(Debug, Clone, PartialEq)]
pub struct StoryColumns {
    pub story: u32,
    /// The frames in thread order.
    pub frames: Vec<FrameColumns>,
}

/// The composed columns of one frame. The frame of text on a path is its
/// text path (class 0xB320). A frame the text does not reach has none.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameColumns {
    pub frame: u32,
    pub columns: Vec<ColumnText>,
}

/// The text one column holds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColumnText {
    pub start: usize,
    pub len: usize,
    /// Where the last line lies, in points below the top of the column
    /// (see `ComposedFrame::depths`).
    pub depth: f64,
}

impl Reader<'_> {
    /// The composition of every frame list (class 0x228) whose chunk
    /// 0x2DD can be read. A list that cannot be read is left out with a
    /// warning in `warnings`.
    pub fn composition(&self, warnings: &mut Vec<String>) -> Vec<StoryColumns> {
        let lists: Vec<u32> = self
            .db
            .classes()
            .iter()
            .filter(|&&(_, c)| c == class::FRAME_LIST)
            .map(|&(u, _)| u)
            .collect();
        let mut out = Vec::new();
        for list in lists {
            match self.frame_list_composition(list) {
                Ok(Some(s)) => out.push(s),
                Ok(None) => {}
                Err(e) => warnings.push(format!("frame list {list}: composition left out: {e}")),
            }
        }
        out
    }

    fn frame_list_composition(&self, list: u32) -> Result<Option<StoryColumns>, Error> {
        let Some(frames) = self.chunk(list, chunk::FRAME_LIST_FRAMES)? else {
            return Ok(None);
        };
        let Some(story) = uid_or_none(self.cursor(&frames).u32()?) else {
            return Ok(None);
        };
        let Some(d) = self.chunk(list, FRAME_LIST_COMPOSITION)? else {
            return Ok(None);
        };
        let mut c = self.cursor(&d);
        c.skip(8)?;
        let n = c.u32()?;
        let mut start = 0usize;
        let mut out: Vec<FrameColumns> = Vec::new();
        for _ in 0..n {
            let len = usize::from(c.u16()?);
            let flags = c.u16()?;
            let column = c.u32()?;
            c.skip(4)?;
            let depth = if flags & COMPOSED != 0 {
                c.skip(8)?;
                Some(c.f64()?)
            } else {
                None
            };
            let items = match (flags & WRAP_ONE != 0, flags & WRAP_TWO != 0) {
                (false, false) => 0,
                (true, false) => 1,
                (false, true) => 2,
                (true, true) => c.u32()?,
            };
            for _ in 0..items {
                // u32 kind (0, 5 and 71 seen), u32 item, and unless the
                // kind is 0 two f64 (a vertical extent of the item). The
                // record end check below catches a kind of another size.
                let kind = c.u32()?;
                c.skip(if kind == 0 { 4 } else { 20 })?;
            }
            let frame = if self.class(column) == Some(class::TEXT_PATH_COLUMN) {
                // Text on a path: chunk 0xB320 of the column names the
                // text path (class 0xB320), then its multi-column frame.
                match self.chunk(column, TEXT_PATH_COLUMN_OWNER)? {
                    Some(d) => uid_or_none(self.cursor(&d).u32()?),
                    None => None,
                }
            } else {
                self.column_frame(column)?
            };
            let Some(frame) = frame else {
                return Err(Error::Corrupt(format!("column {column} has no frame")));
            };
            if out.last().is_none_or(|f| f.frame != frame) {
                out.push(FrameColumns {
                    frame,
                    columns: Vec::new(),
                });
            }
            if let Some(depth) = depth {
                if let Some(f) = out.last_mut() {
                    f.columns.push(ColumnText { start, len, depth });
                }
                start += len;
            }
        }
        // The chunk ends with one u32 after the records.
        if c.remaining() != 4 {
            return Err(Error::Corrupt(format!(
                "{} bytes after {n} column records, 4 expected",
                c.remaining()
            )));
        }
        Ok(Some(StoryColumns { story, frames: out }))
    }

    /// The text frame that owns a frame column: column → multi-column
    /// frame → item.
    pub(super) fn column_frame(&self, column: u32) -> Result<Option<u32>, Error> {
        let Some(h) = self.chunk(column, chunk::ITEM_HIERARCHY)? else {
            return Ok(None);
        };
        let mcf = self.cursor(&h[4..]).u32()?;
        let Some(h) = self.chunk(mcf, chunk::ITEM_HIERARCHY)? else {
            return Ok(None);
        };
        Ok(uid_or_none(self.cursor(&h[4..]).u32()?))
    }
}
