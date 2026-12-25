use crate::error::PickerError;
use crate::models::ResultWithDefaultError;
use crate::picker::{ItemPicker, PickableItem, PickableItemKey};
use skim::helper::item::DefaultSkimItem;
use skim::prelude::*;

pub struct SkimPicker;

impl ItemPicker for SkimPicker {
    fn pick(&self, items: Vec<PickableItem>) -> ResultWithDefaultError<PickableItemKey> {
        pick_with_options(&items, SkimOptions::default().build())
    }
}

fn pick_with_options(
    items: &[PickableItem],
    options: SkimOptions,
) -> ResultWithDefaultError<PickableItemKey> {
    let delimiter = options.delimiter.clone();
    // Match plain text while letting skim render the list's ANSI styles.
    let labels = items
        .iter()
        .map(|item| DefaultSkimItem::new(&item.formatted, true, &[], &[], &delimiter));
    let output = Skim::run_items(options, labels)
        .map_err(|_| Box::new(PickerError::Generic) as Box<dyn std::error::Error + Send>)?;
    if output.is_abort {
        return Err(Box::new(PickerError::Cancelled));
    }
    // rank.index is the original input ordinal, not the filtered row number.
    output
        .selected_items
        .first()
        .and_then(|selected| usize::try_from(selected.rank.index).ok())
        .and_then(|index| items.get(index))
        .map(|item| item.key.clone())
        .ok_or_else(|| Box::new(PickerError::Generic) as _)
}

#[test]
fn filtering_styled_rows_returns_the_original_key() {
    use crate::picker::PickableItemKind;

    let items = [41, 42].map(|id| PickableItem {
        key: PickableItemKey {
            id,
            kind: PickableItemKind::TimeEntry,
        },
        formatted: format!(
            "[0:30:00]  –  Review  \x1b[2m·  2026-12-23 10:00 → 10:30  ID {id}\x1b[0m"
        ),
    });
    let options = SkimOptionsBuilder::default()
        .filter("ID 42")
        .build()
        .unwrap();
    let selected = pick_with_options(&items, options).unwrap();
    assert_eq!(selected.id, 42);
}
