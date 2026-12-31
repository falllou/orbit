//! The items of the Control Panel, and all it can do, for the search of the Start menu. The shell
//! gives their names in the language of Windows. What opens is the item of the shell itself.

use crate::start::rank;
use crate::widgets::typed::fold;
use std::sync::Arc;

/// More than any Windows has.
const MOST: usize = 1000;
const MOST_FOUND: usize = 4;

#[derive(Clone, Debug, PartialEq)]
pub struct Task {
    pub name: String,
    /// The address of the item for the shell (`ITEMIDLIST`), only made by `list`.
    id: Arc<[u8]>,
}

/// The best names for `text`.
pub fn search(text: &str, tasks: &[Task]) -> Vec<Task> {
    let query = fold(text);
    if query.is_empty() {
        return Vec::new();
    }
    let ranked = tasks.iter();
    let mut ranked: Vec<_> = ranked
        .filter_map(|t| Some((rank(&fold(&t.name), &query)?, t)))
        .collect();
    // Of the same rank, the order of the list.
    ranked.sort_by_key(|r| r.0);
    let best = ranked.into_iter().take(MOST_FOUND);
    best.map(|r| r.1.clone()).collect()
}

/// Adds a task unless its name is there already: some are in several groups.
fn add(tasks: &mut Vec<Task>, name: &str, id: &[u8]) {
    let name = name.trim();
    let known = |t: &Task| t.name.to_lowercase() == name.to_lowercase();
    if !name.is_empty() && tasks.len() < MOST && !tasks.iter().any(known) {
        tasks.push(Task {
            name: name.chars().take(200).collect(),
            id: id.into(),
        });
    }
}

#[cfg(windows)]
pub use win::{list, open, probe};

#[cfg(windows)]
mod win {
    use super::*;
    use std::time::Instant;
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::*;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{PCWSTR, Result, w};

    /// "All Control Panel items", then "All tasks", by their class.
    const FOLDERS: [PCWSTR; 2] = [
        w!("shell:::{21EC2020-3AEA-1069-A2DD-08002B30309D}"),
        w!("shell:::{ED7BA470-8E54-465E-825C-99712043E01C}"),
    ];

    /// Can take a second: only on a thread made for the shell. Empty when Windows gives nothing.
    pub fn list() -> Vec<Task> {
        let mut tasks = Vec::new();
        for folder in FOLDERS {
            if let Err(e) = read(folder, &mut tasks) {
                crate::log(&format!("control panel: {}", e.code()));
            }
        }
        tasks
    }

    fn read(folder: PCWSTR, tasks: &mut Vec<Task>) -> Result<()> {
        unsafe {
            let folder: IShellItem = SHCreateItemFromParsingName(folder, None)?;
            let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
            for _ in 0..MOST {
                let mut item = [None];
                let _ = items.Next(&mut item, None);
                let [Some(item)] = item else { break };
                let Ok(text) = item.GetDisplayName(SIGDN_NORMALDISPLAY) else {
                    continue;
                };
                let name = text.to_string().unwrap_or_default();
                CoTaskMemFree(Some(text.0.cast()));
                let Ok(id) = SHGetIDListFromObject(&item) else {
                    continue;
                };
                // SAFETY: the list has the size the shell counts, its end included.
                let bytes = std::slice::from_raw_parts(id.cast(), ILGetSize(Some(id)) as usize);
                add(tasks, &name, bytes);
                ILFree(Some(id));
            }
        }
        Ok(())
    }

    /// As a double click in the folder. On a thread made for the shell.
    pub fn open(task: &Task) -> Result<()> {
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            // It is no file: only its own menu knows how to open it.
            fMask: SEE_MASK_INVOKEIDLIST | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
            nShow: SW_SHOWNORMAL.0,
            lpIDList: task.id.as_ptr().cast_mut().cast(),
            ..Default::default()
        };
        unsafe { ShellExecuteExW(&mut info) }
    }

    /// `--probe-control-panel`: counts what the search can find. Opens nothing, logs no name.
    pub fn probe() -> Result<()> {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
        let start = Instant::now();
        let tasks = list();
        let ms = start.elapsed().as_millis();
        let back = tasks.iter().filter(|t| {
            let item: Result<IShellItem> = unsafe { SHCreateItemFromIDList(t.id.as_ptr().cast()) };
            item.is_ok()
        });
        crate::log(&format!(
            "control panel: {} items in {ms} ms, {} found again, {} bytes",
            tasks.len(),
            back.count(),
            tasks
                .iter()
                .map(|t| t.name.len() + t.id.len())
                .sum::<usize>()
        ));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tasks_are_found_by_their_words() {
        let mut tasks = Vec::new();
        let names = [
            "Options d’alimentation",
            "Modifier les paramètres d’alimentation",
            "Souris",
            "souris ",
            "",
            "Changer l’apparence du pointeur de la souris",
        ];
        for (i, name) in names.into_iter().enumerate() {
            add(&mut tasks, name, &[i as u8]);
        }
        assert_eq!(tasks.len(), 4, "neither twice nor without a name");
        let found = |text: &str, tasks: &[Task]| -> Vec<u8> {
            let found = search(text, tasks);
            found.iter().map(|t| t.id[0]).collect()
        };
        assert_eq!(found("SOURIS", &tasks), [2, 5]);
        assert_eq!(found("parametres alim", &tasks), [1]);
        assert_eq!(found(" ", &tasks), [0; 0]);
        assert_eq!(found("imprimante", &tasks), [0; 0]);
        for i in 0..2 * MOST {
            add(&mut tasks, &format!("souris {i}"), &[0]);
        }
        assert_eq!(tasks.len(), MOST);
        assert_eq!(found("souris", &tasks).len(), MOST_FOUND);
    }
}
