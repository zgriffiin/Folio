//! PDFs written object by object, for tests that need PDF structures PDFium cannot make.

/// A PDF file of the given objects, numbered from 1, with object 1 its catalog.
pub fn raw_pdf(objects: &[&[u8]]) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n", i + 1).bytes());
        out.extend(*body);
        out.extend(b"\nendobj\n");
    }
    let (xref, size) = (out.len(), objects.len() + 1);
    out.extend(format!("xref\n0 {size}\n0000000000 65535 f \n").bytes());
    for offset in offsets {
        out.extend(format!("{offset:010} 00000 n \n").bytes());
    }
    out.extend(format!("trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").bytes());
    out
}

/// A stream object with `data`.
pub fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
    let mut out = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
    out.extend(data);
    out.extend(b"\nendstream");
    out
}

/// Whether the PDF `bytes` holds `text`, in its streams too, which PDFium compresses.
pub fn contains(bytes: &[u8], text: &[u8]) -> bool {
    let mut doc = lopdf::Document::load_mem(bytes).unwrap();
    doc.decompress();
    let mut unpacked = Vec::new();
    doc.save_to(&mut unpacked).unwrap();
    unpacked.windows(text.len()).any(|w| w == text)
}
