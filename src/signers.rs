//! The people who sign PDFs on this PC: each has a name, a signature and initials, drawn on a
//! pad or made from a picture. One of them is the default.

mod base64;
mod ink;
mod json;
mod picture;

pub use ink::strokes_from_points;
pub use json::{from_json, load, save, to_json};
pub use picture::{MAX_FILE as MAX_PICTURE_FILE, picture_from_bytes};

/// A signature or initials.
#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    Strokes(Strokes),
    Picture(Picture),
}

impl Mark {
    /// Width divided by height.
    pub fn aspect(&self) -> f32 {
        match self {
            Self::Strokes(strokes) => strokes.aspect,
            Self::Picture(picture) => picture.width as f32 / picture.height.max(1) as f32,
        }
    }
}

/// Lines drawn with a pen. Points are `[x, y]` in the box around the ink: `[0, 1]` on both axes,
/// from the top-left corner, with y going down.
#[derive(Clone, Debug, PartialEq)]
pub struct Strokes {
    /// The box's width divided by its height.
    pub aspect: f32,
    /// The pen width, as a part of the box height.
    pub width: f32,
    pub lines: Vec<Vec<[f32; 2]>>,
}

/// A picture of a signature, its white made transparent. `rgba` has 4 bytes per pixel, row by
/// row from the top, with straight (not premultiplied) alpha.
#[derive(Clone, PartialEq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl std::fmt::Debug for Picture {
    /// Leaves out the pixels, which would fill a test's failure message.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Picture({}x{})", self.width, self.height)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Signer {
    pub name: String,
    pub signature: Option<Mark>,
    pub initials: Option<Mark>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Signers {
    pub list: Vec<Signer>,
    /// The index of the default signer in `list`.
    pub default: usize,
}

impl Signers {
    pub fn default_signer(&self) -> Option<&Signer> {
        self.list.get(self.default)
    }

    /// Removes a signer. The default stays on the same signer, or moves to the first one when
    /// the default is removed.
    pub fn remove(&mut self, index: usize) {
        if index >= self.list.len() {
            return;
        }
        self.list.remove(index);
        if self.default == index {
            self.default = 0;
        } else if self.default > index {
            self.default -= 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(names: &[&str], default: usize) -> Signers {
        let list = names
            .iter()
            .map(|n| Signer {
                name: (*n).into(),
                ..Signer::default()
            })
            .collect();
        Signers { list, default }
    }

    #[test]
    fn removing_a_signer_keeps_the_default_on_the_same_person() {
        // (default before, removed, default name after)
        let cases = [
            (0, 1, Some("a")),
            (2, 0, Some("c")),
            (1, 1, Some("a")),
            (2, 2, Some("a")),
        ];
        for (default, removed, expected) in cases {
            let mut signers = named(&["a", "b", "c"], default);
            signers.remove(removed);
            let name = signers.default_signer().map(|s| s.name.as_str());
            assert_eq!(name, expected, "default {default}, removed {removed}");
        }
        let mut one = named(&["a"], 0);
        one.remove(0);
        assert!(one.default_signer().is_none());
    }

    #[test]
    fn a_mark_knows_its_aspect() {
        let picture = Mark::Picture(Picture {
            width: 300,
            height: 100,
            rgba: vec![0; 300 * 100 * 4],
        });
        assert!((picture.aspect() - 3.0).abs() < 1e-6);
        let strokes = Mark::Strokes(Strokes {
            aspect: 2.5,
            width: 0.1,
            lines: Vec::new(),
        });
        assert!((strokes.aspect() - 2.5).abs() < 1e-6);
    }
}
