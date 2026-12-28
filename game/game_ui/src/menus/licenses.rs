//! A page at a time keeps text layout bounded even for the dependency inventory.

use sapphire_platform::ContentFs;

use super::MenuModel;

#[derive(Debug, Default)]
pub(super) struct Reader {
    source: Option<ContentFs>,
    pages: Vec<String>,
    current: usize,
}

impl Reader {
    pub(super) fn new(source: ContentFs) -> Self {
        Self { source: Some(source), ..Self::default() }
    }

    pub(super) fn open(&mut self, model: &mut MenuModel) {
        if self.pages.is_empty() {
            let names = ["NOTICES.txt", "content/NOTICES.txt"];
            if let Some(source) = &self.source {
                for (name, result) in names.into_iter().zip(source.packaged_notices()) {
                    match result {
                        Ok(bytes) if !bytes.is_empty() => {
                            pages(&mut self.pages, name, &String::from_utf8_lossy(&bytes))
                        }
                        _ => self.pages.push(format!("{name}\n—")),
                    }
                }
            } else {
                self.pages.extend(names.map(String::from));
            }
        }
        self.current = 0;
        self.show(model);
    }

    pub(super) fn turn(&mut self, model: &mut MenuModel, forward: bool) {
        if self.pages.is_empty() {
            return;
        }
        // A step back from the start reaches the font notices at the end.
        let step = if forward { 1 } else { self.pages.len() - 1 };
        self.current = (self.current + step) % self.pages.len();
        self.show(model);
    }

    fn show(&self, model: &mut MenuModel) {
        model.license_position = format!("{} / {}", self.current + 1, self.pages.len());
        model.license_text.clone_from(&self.pages[self.current]);
    }
}

fn pages(out: &mut Vec<String>, name: &str, mut text: &str) {
    const PAGE: usize = 4096;
    while text.len() > PAGE {
        let block = &text[..text.floor_char_boundary(PAGE)];
        let end = block.rfind('\n').map_or(block.len(), |index| index + 1);
        out.push(format!("{name}\n\n{}", &text[..end]));
        text = &text[end..];
    }
    out.push(format!("{name}\n\n{text}"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_line_and_non_ascii_notice_cross_pages_intact() {
        let text = format!("one\n{}\nlast", "字".repeat(4000));
        let mut blocks = Vec::new();
        pages(&mut blocks, "source", &text);
        assert!(blocks.len() > 2);
        let joined: String = blocks.iter().map(|block| block.strip_prefix("source\n\n").unwrap()).collect();
        assert_eq!(joined, text);
    }
}
