use crate::error::PickerError;
use crate::models::ResultWithDefaultError;
use crate::picker::{ItemPicker, PickableItem, PickableItemKey};
use skim::prelude::*;

pub struct SkimPicker;

impl SkimItem for PickableItem {
    fn text(&self) -> Cow<'_, str> {
        Cow::Borrowed(&self.formatted)
    }
}

impl ItemPicker for SkimPicker {
    fn pick(&self, items: Vec<PickableItem>) -> ResultWithDefaultError<PickableItemKey> {
        // The library defaults to a full-screen, single-selection picker.
        let output = Skim::run_items(SkimOptions::default().build(), items)
            .map_err(|_| Box::new(PickerError::Generic) as Box<dyn std::error::Error + Send>)?;
        if output.is_abort {
            return Err(Box::new(PickerError::Cancelled));
        }
        output
            .selected_items
            .first()
            .and_then(|item| item.downcast_item::<PickableItem>())
            .map(|item| item.key.clone())
            .ok_or_else(|| Box::new(PickerError::Generic) as _)
    }
}
