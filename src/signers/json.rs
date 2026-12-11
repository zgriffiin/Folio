//! The signers file, `signers.json`:
//!
//! `{"version":1,"default":0,"signers":[{"name":..,"signature":MARK|null,"initials":MARK|null}]}`
//!
//! where MARK is `{"strokes":{"aspect":..,"width":..,"lines":[[[x,y],..],..]}}` or
//! `{"picture":{"png":"<Base64 of a PNG file>"}}`.

use super::picture::{from_png, to_png};
use super::{Mark, Picture, Signer, Signers, Strokes, base64};
use crate::fsutil::write_atomically;
use serde_json::{Map, Value, json};
use std::path::Path;

const VERSION: u64 = 1;

/// Numbers are kept to 4 decimals: a ten-thousandth of the ink box is far below a pixel.
fn number(x: f32) -> Value {
    json!((f64::from(x) * 1e4).round() / 1e4)
}

fn mark_to_value(mark: &Mark) -> Result<Value, String> {
    Ok(match mark {
        Mark::Strokes(s) => {
            let lines: Vec<Value> = s
                .lines
                .iter()
                .map(|line| line.iter().map(|p| json!([number(p[0]), number(p[1])])).collect())
                .collect();
            json!({"strokes": {"aspect": number(s.aspect), "width": number(s.width), "lines": lines}})
        }
        Mark::Picture(p) => json!({"picture": {"png": base64::encode(&to_png(p)?)}}),
    })
}

fn optional_mark(mark: Option<&Mark>) -> Result<Value, String> {
    mark.map_or(Ok(Value::Null), mark_to_value)
}

/// The file's text. Pictures are made into PNG, which takes a moment for large ones.
pub fn to_json(signers: &Signers) -> Result<String, String> {
    let list = signers
        .list
        .iter()
        .map(|s| {
            Ok(json!({
                "name": s.name,
                "signature": optional_mark(s.signature.as_ref())?,
                "initials": optional_mark(s.initials.as_ref())?,
            }))
        })
        .collect::<Result<Vec<Value>, String>>()?;
    let value = json!({"version": VERSION, "default": signers.default, "signers": list});
    Ok(value.to_string())
}

fn field<'a>(object: &'a Map<String, Value>, key: &str) -> Result<&'a Value, String> {
    object.get(key).ok_or_else(|| format!("\"{key}\" is missing."))
}

fn object<'a>(value: &'a Value, what: &str) -> Result<&'a Map<String, Value>, String> {
    value.as_object().ok_or_else(|| format!("{what} is not an object."))
}

fn float(value: &Value, what: &str) -> Result<f32, String> {
    value
        .as_f64()
        .map(|x| x as f32)
        .filter(|x| x.is_finite())
        .ok_or_else(|| format!("{what} is not a number."))
}

fn point(value: &Value) -> Result<[f32; 2], String> {
    match value.as_array().map(Vec::as_slice) {
        Some([x, y]) => Ok([
            float(x, "A point")?.clamp(0.0, 1.0),
            float(y, "A point")?.clamp(0.0, 1.0),
        ]),
        _ => Err("A point is not a pair of numbers.".into()),
    }
}

fn strokes_from_value(value: &Value) -> Result<Strokes, String> {
    let strokes = object(value, "\"strokes\"")?;
    let aspect = float(field(strokes, "aspect")?, "\"aspect\"")?;
    let width = float(field(strokes, "width")?, "\"width\"")?;
    if aspect <= 0.0 || width < 0.0 {
        return Err("The size of a drawing is wrong.".into());
    }
    let lines = field(strokes, "lines")?
        .as_array()
        .ok_or("\"lines\" is not a list.")?
        .iter()
        .map(|line| {
            let points = line.as_array().ok_or("A line is not a list.")?;
            points.iter().map(point).collect::<Result<Vec<_>, String>>()
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(Strokes { aspect, width, lines })
}

fn picture_from_value(value: &Value) -> Result<Picture, String> {
    let png = field(object(value, "\"picture\"")?, "png")?
        .as_str()
        .ok_or("\"png\" is not text.")?;
    from_png(&base64::decode(png)?)
}

fn mark_from_value(value: &Value) -> Result<Option<Mark>, String> {
    if value.is_null() {
        return Ok(None);
    }
    let mark = object(value, "A signature")?;
    match (mark.get("strokes"), mark.get("picture")) {
        (Some(strokes), None) => Ok(Some(Mark::Strokes(strokes_from_value(strokes)?))),
        (None, Some(picture)) => Ok(Some(Mark::Picture(picture_from_value(picture)?))),
        _ => Err("A signature is neither a drawing nor a picture.".into()),
    }
}

fn signer_from_value(value: &Value) -> Result<Signer, String> {
    let signer = object(value, "A signer")?;
    Ok(Signer {
        name: field(signer, "name")?.as_str().ok_or("A name is not text.")?.to_owned(),
        signature: mark_from_value(field(signer, "signature")?)?,
        initials: mark_from_value(field(signer, "initials")?)?,
    })
}

/// Reads the file's text. Anything damaged is an error, so nothing is lost without a word.
pub fn from_json(text: &str) -> Result<Signers, String> {
    let value: Value = serde_json::from_str(text).map_err(|e| format!("It is not valid JSON ({e})."))?;
    let file = object(&value, "The file")?;
    match field(file, "version")?.as_u64() {
        Some(VERSION) => {}
        Some(v) if v > VERSION => return Err("It was saved by a newer Folio.".into()),
        _ => return Err("Its version is not known.".into()),
    }
    let list = field(file, "signers")?
        .as_array()
        .ok_or("\"signers\" is not a list.")?
        .iter()
        .map(signer_from_value)
        .collect::<Result<Vec<_>, String>>()?;
    let default = field(file, "default")?.as_u64().ok_or("\"default\" is not a number.")?;
    let default = usize::try_from(default).ok().filter(|&d| d < list.len()).unwrap_or(0);
    Ok(Signers { list, default })
}

/// Reads the signers file; `Ok(None)` when there is none yet.
pub fn load(path: &Path) -> Result<Option<Signers>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => from_json(&text).map(Some),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// Writes the signers file through a temporary file, so a failure never damages the old one.
pub fn save(path: &Path, signers: &Signers) -> Result<(), String> {
    let text = to_json(signers)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    write_atomically(path, text.as_bytes()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsutil::TempDir;

    fn sample() -> Signers {
        let strokes = Strokes {
            aspect: 2.5,
            width: 0.125,
            lines: vec![vec![[0.0, 0.5], [0.25, 0.75], [1.0, 1.0]], vec![[0.5, 0.5]]],
        };
        let picture = Picture {
            width: 2,
            height: 1,
            rgba: vec![10, 20, 30, 255, 40, 50, 60, 0],
        };
        let ann = Signer {
            name: "Ann \"A\" Lee".into(),
            signature: Some(Mark::Strokes(strokes)),
            initials: Some(Mark::Picture(picture)),
        };
        let bo = Signer {
            name: "Bo".into(),
            ..Signer::default()
        };
        Signers {
            list: vec![ann, bo],
            default: 1,
        }
    }

    #[test]
    fn signers_survive_a_save_and_load() {
        let dir = TempDir::new("signers-save");
        let path = dir.path().join("Folio").join("signers.json");
        assert_eq!(load(&path), Ok(None), "no file yet");
        save(&path, &sample()).unwrap();
        assert_eq!(load(&path), Ok(Some(sample())));
        save(&path, &Signers::default()).unwrap();
        assert_eq!(load(&path), Ok(Some(Signers::default())));
    }

    #[test]
    fn a_damaged_file_is_an_error() {
        let good = to_json(&sample()).unwrap();
        let cases = [
            String::new(),
            good[..good.len() / 2].to_string(),
            "[]".into(),
            good.replace("\"version\":1", "\"version\":2"),
            good.replace("\"version\":1", "\"version\":\"1\""),
            good.replace("\"name\":\"Bo\"", "\"name\":7"),
            good.replace("\"aspect\":2.5", "\"aspect\":-1"),
            good.replace("\"png\":\"", "\"png\":\"!"),
            good.replace("\"strokes\"", "\"stroke\""),
            good.replace("[0.25,0.75]", "[0.25]"),
        ];
        for text in cases {
            assert!(from_json(&text).is_err(), "{text}");
        }
    }

    #[test]
    fn a_default_out_of_range_falls_back_to_the_first() {
        let text = to_json(&sample()).unwrap().replace("\"default\":1", "\"default\":9");
        assert_eq!(from_json(&text).unwrap().default, 0);
    }
}
