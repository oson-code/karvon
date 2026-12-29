use tauri::{
    AppHandle, Wry,
    menu::{CheckMenuItem, IsMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu},
};

use super::entries::Entry;

/// The menu on the screen.
///
/// It stays the same object, because Linux cannot replace it. Its entries are replaced as a whole:
/// Linux also never shows a new title of an existing submenu.
pub(super) struct TrayMenu {
    app: AppHandle,
    pub(super) root: Menu<Wry>,
    /// What is on the screen, except for the check marks.
    shown: Vec<Entry>,
    checks: Vec<CheckMenuItem<Wry>>,
}

impl TrayMenu {
    pub(super) fn new(app: &AppHandle) -> tauri::Result<Self> {
        Ok(Self {
            app: app.clone(),
            root: Menu::new(app)?,
            shown: Vec::new(),
            checks: Vec::new(),
        })
    }

    /// Shows `entries`. If only check marks differ, an open menu stays open.
    pub(super) fn show(&mut self, entries: Vec<Entry>) -> tauri::Result<()> {
        let mut marks = Vec::new();
        let entries = without_marks(entries, &mut marks);
        if entries != self.shown {
            while self.root.remove_at(0)?.is_some() {}
            self.checks.clear();
            for item in self.build(&entries)? {
                self.root.append(item.as_ref())?;
            }
            self.shown = entries;
        }
        for (check, is_checked) in self.checks.iter().zip(marks) {
            check.set_checked(is_checked)?;
        }
        Ok(())
    }

    fn build(&mut self, entries: &[Entry]) -> tauri::Result<Vec<Box<dyn IsMenuItem<Wry>>>> {
        entries.iter().map(|entry| self.build_one(entry)).collect()
    }

    fn build_one(&mut self, entry: &Entry) -> tauri::Result<Box<dyn IsMenuItem<Wry>>> {
        const NO_SHORTCUT: Option<&str> = None;
        let app = &self.app;
        Ok(match entry {
            Entry::Text(text) => Box::new(MenuItem::new(app, plain(text), false, NO_SHORTCUT)?),
            Entry::Line => Box::new(PredefinedMenuItem::separator(app)?),
            Entry::Item { label, action } => {
                let id = action.id();
                Box::new(MenuItem::with_id(app, id, plain(label), true, NO_SHORTCUT)?)
            }
            Entry::Check {
                label,
                action,
                is_checked,
                is_enabled,
            } => {
                let (id, label) = (action.id(), plain(label));
                let check =
                    CheckMenuItem::with_id(app, id, label, *is_enabled, *is_checked, NO_SHORTCUT)?;
                self.checks.push(check.clone());
                Box::new(check)
            }
            Entry::Menu { label, entries } => {
                let menu = Submenu::new(app, plain(label), !entries.is_empty())?;
                for item in self.build(entries)? {
                    menu.append(item.as_ref())?;
                }
                Box::new(menu)
            }
        })
    }
}

/// Takes the check marks out of `entries`, in the order in which [`TrayMenu::build`] meets them.
fn without_marks(entries: Vec<Entry>, marks: &mut Vec<bool>) -> Vec<Entry> {
    let entries = entries.into_iter().map(|entry| match entry {
        Entry::Check {
            label,
            action,
            is_checked,
            is_enabled,
        } => {
            marks.push(is_checked);
            Entry::Check {
                label,
                action,
                is_checked: false,
                is_enabled,
            }
        }
        Entry::Menu { label, entries } => Entry::Menu {
            label,
            entries: without_marks(entries, marks),
        },
        other => other,
    });
    entries.collect()
}

/// Menus take a single `&` as the mark of a shortcut.
fn plain(text: &str) -> String {
    text.replace('&', "&&")
}
