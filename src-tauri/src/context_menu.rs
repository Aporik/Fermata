//! WebView2's own right-click menu, cut down to its editing items. A menu the page draws cancels
//! the event before WebView2 asks, and frames of other sites need no script this way.

/// Names WebView2 gives the items that stay. Everything else acts on a page, not on the app.
const EDITING: [&str; 9] = [
    "undo",
    "redo",
    "cut",
    "copy",
    "paste",
    "pasteAndMatchStyle",
    "selectAll",
    "emoji",
    "spellCheck",
];

struct Item {
    name: String,
    separator: bool,
}

/// Which of `items` stay, with one separator between groups that do.
fn kept(items: &[Item]) -> Vec<bool> {
    let mut kept = vec![false; items.len()];
    let mut separator = None;
    let mut any = false;
    for (index, item) in items.iter().enumerate() {
        if item.separator {
            if any && separator.is_none() {
                separator = Some(index);
            }
        } else if EDITING.contains(&item.name.as_str()) {
            if let Some(separator) = separator.take() {
                kept[separator] = true;
            }
            kept[index] = true;
            any = true;
        }
    }
    kept
}

/// Filters the menu of every WebView the app opens.
#[cfg(not(test))]
pub fn plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri::plugin::Builder::new("context-menu")
        .on_webview_ready(|webview| {
            #[cfg(windows)]
            if let Err(error) = webview.with_webview(|native| {
                if let Err(error) = native::filter(&native.controller()) {
                    eprintln!("the context menu keeps its defaults: {error}");
                }
            }) {
                eprintln!("the context menu keeps its defaults: {error}");
            }
            #[cfg(not(windows))]
            let _ = webview;
        })
        .build()
}

#[cfg(all(windows, not(test)))]
mod native {
    use webview2_com::ContextMenuRequestedEventHandler;
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND, COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SEPARATOR,
        ICoreWebView2_11, ICoreWebView2ContextMenuRequestedEventArgs, ICoreWebView2Controller,
    };
    use windows::core::{Interface, PWSTR, Result};

    use super::{Item, kept};

    pub fn filter(controller: &ICoreWebView2Controller) -> Result<()> {
        let handler = ContextMenuRequestedEventHandler::create(Box::new(|_, args| {
            if let Some(args) = args
                && cut(&args).is_err()
            {
                // SAFETY: WebView2 calls the handler on its own thread with live arguments.
                unsafe { args.SetHandled(true)? };
            }
            Ok(())
        }));
        let mut token = 0;
        // SAFETY: `with_webview` runs on the thread that owns the controller, and the handler
        // lives as long as the WebView.
        unsafe {
            controller
                .CoreWebView2()?
                .cast::<ICoreWebView2_11>()?
                .add_ContextMenuRequested(&handler, &mut token)
        }
    }

    /// Removes the items that go, and opens no menu when none stays.
    fn cut(args: &ICoreWebView2ContextMenuRequestedEventArgs) -> Result<()> {
        // SAFETY: WebView2 calls the handler on its own thread with live arguments, and
        // `take_pwstr` frees the name it hands over.
        unsafe {
            let menu = args.MenuItems()?;
            let mut count = 0;
            menu.Count(&mut count)?;
            let mut items = Vec::new();
            for index in 0..count {
                let item = menu.GetValueAtIndex(index)?;
                let mut name = PWSTR::null();
                item.Name(&mut name)?;
                let mut kind = COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND::default();
                item.Kind(&mut kind)?;
                items.push(Item {
                    name: webview2_com::take_pwstr(name),
                    separator: kind == COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SEPARATOR,
                });
            }
            let kept = kept(&items);
            for index in (0..count).rev() {
                if !kept[index as usize] {
                    menu.RemoveValueAtIndex(index)?;
                }
            }
            if !kept.contains(&true) {
                args.SetHandled(true)?;
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Item, kept};

    fn left(names: &str) -> String {
        let items: Vec<Item> = names
            .split(' ')
            .map(|name| Item {
                name: name.to_owned(),
                separator: name == "-",
            })
            .collect();
        let kept = kept(&items);
        let names = items.iter().zip(kept).filter(|(_, kept)| *kept);
        names
            .map(|(item, _)| item.name.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn page_actions_leave_nothing() {
        assert_eq!(
            left("back forward reload - saveAs print - inspectElement"),
            ""
        );
    }

    #[test]
    fn editing_stays_with_one_separator_between_groups() {
        assert_eq!(
            left(
                "emoji - undo redo - cut copy paste pasteAndMatchStyle - webCapture - selectAll - inspectElement"
            ),
            "emoji - undo redo - cut copy paste pasteAndMatchStyle - selectAll"
        );
        assert_eq!(
            left("openLinkInNewWindow copyLinkLocation - copy - share - print"),
            "copy"
        );
    }
}
