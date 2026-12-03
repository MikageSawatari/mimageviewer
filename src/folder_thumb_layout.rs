//! Pure admission policy shared by UI requests, catalog retention, and Remote.

use std::path::Path;

use crate::folder_thumb_pins::{FileKind, FolderPin, FolderPinSource};
use crate::grid_item::GridItem;
use crate::settings::FolderThumbLayout;

pub(crate) struct FolderLayoutInputs<'a> {
    pub configured: FolderThumbLayout,
    pub item: &'a GridItem,
    pub item_pin_registered: bool,
    pub container: Option<&'a Path>,
    pub container_pin: Option<&'a FolderPin>,
    pub items_are_drive_list: bool,
}

pub(crate) fn folder_thumb_layout_for(inputs: &FolderLayoutInputs<'_>) -> FolderThumbLayout {
    if inputs.configured == FolderThumbLayout::Grid4
        && matches!(inputs.item, GridItem::Folder(_))
        && !inputs.item_pin_registered
        && !is_drive_list_pin_target(
            inputs.container,
            inputs.items_are_drive_list,
            inputs.container_pin,
            inputs.item,
        )
    {
        FolderThumbLayout::Grid4
    } else {
        FolderThumbLayout::Single
    }
}

pub(crate) fn is_drive_list_pin_target(
    container: Option<&Path>,
    items_are_drive_list: bool,
    container_pin: Option<&FolderPin>,
    item: &GridItem,
) -> bool {
    let Some(container) = container else {
        return false;
    };
    if items_are_drive_list || !crate::path_key::is_drive_or_share_root(container) {
        return false;
    }
    let Some(source) = crate::folder_thumb_pins::source_from_grid_item(container, item) else {
        return false;
    };
    if matches!(
        source,
        FolderPinSource::File {
            kind: FileKind::Video,
            ..
        }
    ) {
        return false;
    }
    container_pin.is_some_and(|pin| pin.source == source)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_grid_layout_policy_table() {
        let folder = GridItem::Folder(r"C:\cover".into());
        let image = GridItem::Image(r"C:\cover.jpg".into());
        let pin: FolderPin = FolderPinSource::File {
            rel: "cover".into(),
            kind: FileKind::Folder,
        }
        .into();
        for (configured, item, registered, container, container_pin, drive_list, expected) in [
            (
                FolderThumbLayout::Grid4,
                &folder,
                false,
                None,
                None,
                false,
                FolderThumbLayout::Grid4,
            ),
            (
                FolderThumbLayout::Single,
                &folder,
                false,
                None,
                None,
                false,
                FolderThumbLayout::Single,
            ),
            (
                FolderThumbLayout::Grid4,
                &image,
                false,
                None,
                None,
                false,
                FolderThumbLayout::Single,
            ),
            (
                FolderThumbLayout::Grid4,
                &folder,
                true,
                None,
                None,
                false,
                FolderThumbLayout::Single,
            ),
            (
                FolderThumbLayout::Grid4,
                &folder,
                false,
                Some(Path::new(r"C:\")),
                Some(&pin),
                false,
                FolderThumbLayout::Single,
            ),
            (
                FolderThumbLayout::Grid4,
                &folder,
                false,
                Some(Path::new(r"C:\")),
                Some(&pin),
                true,
                FolderThumbLayout::Grid4,
            ),
            (
                FolderThumbLayout::Grid4,
                &folder,
                false,
                Some(Path::new(r"C:\elsewhere")),
                Some(&pin),
                false,
                FolderThumbLayout::Grid4,
            ),
        ] {
            assert_eq!(
                folder_thumb_layout_for(&FolderLayoutInputs {
                    configured,
                    item,
                    item_pin_registered: registered,
                    container,
                    container_pin,
                    items_are_drive_list: drive_list,
                }),
                expected
            );
        }
    }

    #[test]
    fn folder_grid_drive_pin_target_preserves_video_exception_and_item_identity() {
        let root = Some(Path::new(r"C:\"));
        let folder_pin: FolderPin = FolderPinSource::File {
            rel: "cover".into(),
            kind: FileKind::Folder,
        }
        .into();
        assert!(!is_drive_list_pin_target(
            root,
            false,
            Some(&folder_pin),
            &GridItem::Folder(r"C:\other".into())
        ));
        let video_pin: FolderPin = FolderPinSource::File {
            rel: "cover.mp4".into(),
            kind: FileKind::Video,
        }
        .into();
        assert!(!is_drive_list_pin_target(
            root,
            false,
            Some(&video_pin),
            &GridItem::Video(r"C:\cover.mp4".into())
        ));
    }
}
