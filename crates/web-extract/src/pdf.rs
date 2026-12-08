//! PDF text extraction via `pdf-extract` / `lopdf`, with scanned-page and table warnings.

use std::panic::{catch_unwind, AssertUnwindSafe};

use pdf_extract::{encryption::DecryptionError, output_doc_page, Document, Error as LopdfError, Object, ObjectId, OutputError, PlainTextOutput};
use serde::{Deserialize, Serialize};

use crate::{squeeze, Block, Extracted, Kind};

/// Cap pages processed per PDF so huge documents stay bounded in memory and time.
pub const MAX_PDF_PAGES: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PdfError {
    Encrypted,
    Invalid(String),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PdfReport {
    pub extracted: Extracted,
    pub pages: usize,
    pub scanned_pages: usize,
    pub truncated_pages: usize,
    pub has_tables: bool,
    pub notes: Vec<String>,
}

/// Extracts text blocks, title and warnings from raw PDF bytes.
pub fn extract_pdf(bytes: &[u8]) -> Result<PdfReport, PdfError> {
    let head = &bytes[..bytes.len().min(1024)];
    if !head.windows(5).any(|w| w == b"%PDF-") {
        return Err(PdfError::Invalid("response is not a valid PDF header".into()));
    }
    let caught = catch_unwind(AssertUnwindSafe(|| extract_inner(bytes)));
    match caught {
        Ok(res) => res,
        Err(_) => Err(PdfError::Invalid("PDF parser failed unexpectedly on malformed input".into())),
    }
}

fn extract_inner(bytes: &[u8]) -> Result<PdfReport, PdfError> {
    let mut doc = Document::load_mem(bytes).map_err(|e| PdfError::Invalid(format!("cannot read PDF: {e}")))?;
    if doc.is_encrypted() {
        if let Err(err) = doc.decrypt("") {
            if matches!(err, LopdfError::Decryption(DecryptionError::IncorrectPassword)) {
                return Err(PdfError::Encrypted);
            }
            return Err(PdfError::Invalid(format!("cannot decrypt PDF: {err}")));
        }
    }

    let title = read_title(&doc);
    let pages_map = doc.get_pages();
    let total_pages = pages_map.len();
    if total_pages == 0 {
        return Err(PdfError::Invalid("PDF contains no pages".into()));
    }

    let limit = total_pages.min(MAX_PDF_PAGES);
    let truncated_pages = total_pages.saturating_sub(limit);
    let mut blocks = Vec::new();
    let mut scanned_pages = 0usize;
    let mut has_tables = false;
    let mut total_chars = 0usize;

    for (idx, (page_num, page_id)) in pages_map.iter().enumerate() {
        if idx >= limit {
            break;
        }
        let mut raw_page = String::new();
        let page_ok = match output_doc_page(&doc, &mut PlainTextOutput::new(&mut raw_page), *page_num) {
            Ok(()) => true,
            Err(OutputError::PdfError(LopdfError::Decryption(DecryptionError::IncorrectPassword))) => {
                return Err(PdfError::Encrypted);
            }
            Err(_) => false,
        };

        let cleaned = clean_pdf_text(&raw_page);
        let non_ws: usize = cleaned.chars().filter(|c| !c.is_whitespace()).count();
        if !page_ok || (non_ws < 20 && (non_ws == 0 || page_has_images(&doc, *page_id))) {
            scanned_pages += 1;
        }
        if non_ws == 0 {
            continue;
        }
        total_chars += non_ws;
        if looks_like_table(&cleaned) {
            has_tables = true;
        }
        if total_pages > 1 {
            blocks.push(Block { kind: Kind::Heading, text: format!("## Page {page_num}"), lang: String::new() });
        }
        push_paragraphs(&cleaned, &mut blocks);
    }

    let mut notes = Vec::new();
    if truncated_pages > 0 {
        notes.push(format!("extracted first {limit} of {total_pages} PDF pages ({truncated_pages} omitted)"));
    } else {
        notes.push(format!("extracted from PDF ({total_pages} page(s))"));
    }

    if total_chars < 40 && scanned_pages > 0 {
        notes.push(format!(
            "PDF appears scanned or image-only ({scanned_pages}/{total_pages} page(s) without selectable text; OCR is not included; use download to save)"
        ));
        if blocks.is_empty() {
            blocks.push(Block {
                kind: Kind::Quote,
                text: format!(
                    "This PDF has {total_pages} page(s) with little or no selectable text (likely scanned images; OCR is not included). Use download to inspect it locally."
                ),
                lang: String::new(),
            });
        }
    } else if scanned_pages > 0 {
        notes.push(format!(
            "{scanned_pages} of {total_pages} PDF page(s) had little or no selectable text (may be scanned images)"
        ));
    }

    if has_tables {
        notes.push("PDF text extraction flattens layout; tables or multi-column sections may need downloading the PDF to verify".into());
    }

    Ok(PdfReport {
        extracted: Extracted { title, blocks, links: Vec::new(), forms: Vec::new(), images: Vec::new(), removed: 0, main_only: false },
        pages: total_pages,
        scanned_pages,
        truncated_pages,
        has_tables,
        notes,
    })
}

fn read_title(doc: &Document) -> String {
    let Ok(info_obj) = doc.trailer.get(b"Info") else { return String::new() };
    let info_dict = match info_obj {
        Object::Reference(id) => doc.get_dictionary(*id).ok(),
        Object::Dictionary(d) => Some(d),
        _ => None,
    };
    let Some(dict) = info_dict else { return String::new() };
    let Ok(title_obj) = dict.get(b"Title") else { return String::new() };
    let bytes = match title_obj {
        Object::String(b, _) => b.as_slice(),
        Object::Reference(id) => match doc.get_object(*id) {
            Ok(Object::String(b, _)) => b.as_slice(),
            _ => return String::new(),
        },
        _ => return String::new(),
    };
    decode_pdf_string(bytes)
}

fn decode_pdf_string(bytes: &[u8]) -> String {
    let raw = if bytes.starts_with(&[0xFE, 0xFF]) && bytes.len() >= 4 {
        let units: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    };
    squeeze(&raw)
}

fn page_has_images(doc: &Document, page_id: ObjectId) -> bool {
    let Ok((resources, _)) = doc.get_page_resources(page_id) else {
        return false;
    };
    let Some(res) = resources else { return false };
    let Ok(xobj) = res.get(b"XObject") else { return false };
    let xdict = match xobj {
        Object::Reference(id) => doc.get_dictionary(*id).ok(),
        Object::Dictionary(d) => Some(d),
        _ => None,
    };
    let Some(dict) = xdict else { return false };
    dict.iter().any(|(_, obj)| {
        let stream = match obj {
            Object::Reference(id) => doc.get_object(*id).ok().and_then(|o| o.as_stream().ok()),
            Object::Stream(s) => Some(s),
            _ => None,
        };
        stream.is_some_and(|s| s.dict.get(b"Subtype").ok().and_then(|v| v.as_name().ok()) == Some(b"Image"))
    })
}

fn clean_pdf_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        match c {
            '\r' => {}
            '\u{000c}' => out.push_str("\n\n"),
            '\n' | '\t' => out.push(c),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

fn push_paragraphs(text: &str, blocks: &mut Vec<Block>) {
    for para in text.split("\n\n") {
        let lines: Vec<String> = para
            .lines()
            .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|l| !l.is_empty())
            .collect();
        if !lines.is_empty() {
            blocks.push(Block { kind: Kind::Text, text: lines.join("\n"), lang: String::new() });
        }
    }
}

/// Heuristic: consecutive lines with multiple separated columns (`   ` gaps or tabs).
fn looks_like_table(text: &str) -> bool {
    let mut column_lines = 0usize;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let multi_gap = trimmed.split("   ").filter(|part| !part.trim().is_empty()).count() >= 3;
        let tabbed = trimmed.split('\t').filter(|part| !part.trim().is_empty()).count() >= 3;
        if multi_gap || tabbed {
            column_lines += 1;
            if column_lines >= 2 {
                return true;
            }
        } else {
            column_lines = 0;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use pdf_extract::content::{Content, Operation};
    use pdf_extract::{dictionary, Document, Object, Stream};

    fn make_pdf(title: Option<&str>, pages_ops: Vec<Vec<Operation>>, with_image: bool) -> Vec<u8> {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let font_id = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Helvetica",
        });
        let img_id = with_image.then(|| {
            doc.add_object(Stream::new(
                dictionary! {
                    "Type" => "XObject",
                    "Subtype" => "Image",
                    "Width" => 1,
                    "Height" => 1,
                    "ColorSpace" => "DeviceGray",
                    "BitsPerComponent" => 8,
                },
                vec![0u8],
            ))
        });

        let mut page_ids = Vec::new();
        for ops in pages_ops {
            let mut resources = dictionary! {
                "Font" => dictionary! {
                    "F1" => font_id,
                },
            };
            if let Some(id) = img_id {
                resources.set("XObject", dictionary! { "Im1" => id });
            }
            let resources_id = doc.add_object(resources);
            let content = Content { operations: ops };
            let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
            let page_id = doc.add_object(dictionary! {
                "Type" => "Page",
                "Parent" => pages_id,
                "Resources" => resources_id,
                "Contents" => content_id,
                "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            });
            page_ids.push(Object::Reference(page_id));
        }

        let count = page_ids.len() as i64;
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => page_ids,
                "Count" => count,
            }),
        );
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);
        if let Some(t) = title {
            let info_id = doc.add_object(dictionary! {
                "Title" => Object::string_literal(t),
            });
            doc.trailer.set("Info", info_id);
        }
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        out
    }

    fn text_ops(lines: &[&str]) -> Vec<Operation> {
        let mut ops = vec![
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), 12.into()]),
            Operation::new("Td", vec![72.into(), 720.into()]),
        ];
        for (i, line) in lines.iter().enumerate() {
            if i > 0 {
                ops.push(Operation::new("Td", vec![0.into(), (-18).into()]));
            }
            ops.push(Operation::new("Tj", vec![Object::string_literal(*line)]));
        }
        ops.push(Operation::new("ET", vec![]));
        ops
    }

    #[test]
    fn extracts_text_and_title_from_pdf() {
        let pdf = make_pdf(
            Some("Rust Guide"),
            vec![
                text_ops(&["Hello from PDF page one.", "Second line of text."]),
                text_ops(&["Page two content is here."]),
            ],
            false,
        );
        let report = extract_pdf(&pdf).unwrap();
        assert_eq!(report.pages, 2);
        assert_eq!(report.scanned_pages, 0);
        assert_eq!(report.extracted.title, "Rust Guide");
        let joined = report.extracted.blocks.iter().map(|b| b.text.as_str()).collect::<Vec<_>>().join("\n");
        assert!(joined.contains("## Page 1"), "{joined}");
        assert!(joined.contains("Hello from PDF page one."), "{joined}");
        assert!(joined.contains("## Page 2"), "{joined}");
        assert!(joined.contains("Page two content is here."), "{joined}");
    }

    #[test]
    fn reports_scanned_image_only_pdf() {
        let ops = vec![Operation::new("Do", vec!["Im1".into()])];
        let pdf = make_pdf(None, vec![ops], true);
        let report = extract_pdf(&pdf).unwrap();
        assert_eq!(report.pages, 1);
        assert_eq!(report.scanned_pages, 1);
        assert!(report.notes.iter().any(|n| n.contains("scanned")), "{:?}", report.notes);
        assert!(!report.extracted.blocks.is_empty());
    }

    #[test]
    fn reports_table_layout_warning() {
        let table = "Name\tRole\tCount\nAlpha\tWorker\t12\nBeta\tReader\t34";
        assert!(looks_like_table(table));
        let spaced = "ColA    ColB    ColC\n100     200     300";
        assert!(looks_like_table(spaced));
    }

    #[test]
    fn rejects_invalid_bytes() {
        assert!(matches!(extract_pdf(b"<html>not pdf</html>"), Err(PdfError::Invalid(_))));
        assert!(matches!(extract_pdf(b"%PDF-1.4\ncorrupt"), Err(PdfError::Invalid(_))));
    }
}
