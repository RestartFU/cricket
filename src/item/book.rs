use super::Stack;
use crate::registry::Registry;
use anyhow::{Result, bail, ensure};
use rustytunnel::{
    nbt::{Compound, Value},
    protocol::{BookEdit, packet::book_edit::constants::*},
};

impl Stack {
    pub fn book_pages(&self) -> Vec<&str> {
        let Some(Value::List(pages)) = self.nbt().get("pages") else {
            return vec![];
        };
        pages
            .iter()
            .filter_map(|page| {
                let Value::Compound(data) = page else {
                    return None;
                };
                let Value::String(text) = data.get("text")? else {
                    return None;
                };
                Some(text.as_str())
            })
            .collect()
    }

    pub fn edit_book(&self, registry: &Registry, edit: &BookEdit) -> Result<Self> {
        ensure!(
            self.name() == "minecraft:writable_book",
            "expected a writable book"
        );
        ensure!((0..50).contains(&edit.page_number), "invalid book page");
        ensure!(edit.text.len() <= 256, "page exceeds 256 bytes");
        let page = edit.page_number as usize;
        let mut pages = self.book_pages();
        let mut tag = self.nbt().clone();
        let mut name = self.name();
        match edit.action_type as i32 {
            BOOK_ACTION_REPLACE_PAGE => {
                if page >= pages.len() {
                    pages.resize(page + 1, "");
                }
                pages[page] = &edit.text;
            }
            BOOK_ACTION_ADD_PAGE => {
                ensure!(
                    pages.len() < 50 && page <= pages.len() + 2,
                    "cannot insert book page"
                );
                if page >= pages.len() {
                    pages.resize(page + 1, "");
                } else {
                    pages.insert(page, &edit.text);
                }
            }
            BOOK_ACTION_DELETE_PAGE => {
                if page < pages.len() {
                    pages.remove(page);
                }
            }
            BOOK_ACTION_SWAP_PAGES => {
                ensure!(
                    (0..50).contains(&edit.secondary_page_number),
                    "invalid second page"
                );
                let second = edit.secondary_page_number as usize;
                if page.max(second) < pages.len() {
                    pages.swap(page, second);
                }
            }
            BOOK_ACTION_SIGN => {
                name = "minecraft:written_book";
                tag.insert("title".into(), Value::String(edit.title.clone()));
                tag.insert("author".into(), Value::String(edit.author.clone()));
                tag.insert("generation".into(), Value::Byte(0));
            }
            _ => bail!("unknown book action"),
        }
        if pages.is_empty() && name == self.name() {
            tag.remove("pages");
        } else {
            let data = pages
                .into_iter()
                .map(|text| {
                    Value::Compound(Compound::from([(
                        "text".into(),
                        Value::String(text.into()),
                    )]))
                })
                .collect();
            tag.insert("pages".into(), Value::List(data));
        }
        Ok(Self::new(registry, name, self.count())?.with_nbt(tag))
    }
}
