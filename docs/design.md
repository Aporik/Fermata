# Design

The look and the layouts come from OshiArchive. [Tokens](../src/ui/tokens.css) and [components](../src/ui/components/) hold the values. Run `mise run dev:ui` to see the app on fixtures, or add `?variant=components` for every component. `&delay=1500` holds every read back to show its skeleton. This page keeps the rules that code cannot show.

A color, a text size, a corner and a space come from a token, and `src/ui/tokens.test.mjs` fails a number in their place. Padding, margins and gaps take `--space-*`. An odd pixel there is an optical correction, and a number over 32 px that is off the scale is a size.

## Chrome and color

- Chrome is neutral. Color is for status only, and a status always has a label, an icon, and a tone together.
- Never put glass on glass. A modal dims the window without blurring it.
- Let content scroll under floating controls. Do not cut it off with a line.
- Show hover with color or a faint fill. Never underline on hover.
- Draw as few borders as possible, and never one inside another. A fill or a gap separates as well.
- A view has one filled primary button.
- A badge marks only an exception a person must notice. The normal case and plain facts get none.
- Nothing pulses to draw the eye, and no icon only decorates.
- A chart draws straight lines and square marks, and shows a point that stands alone.

## Saying less

- Delete text a person can act without. A label is enough for a field or a setting. What helps but is not needed goes in a tooltip, and so does what an icon does.
- Show a fact once on a screen, and drop one a person cannot act on, such as a count, a time or a total. Hide a section that does not apply.
- Copy is plain and literal, in words a viewer knows, with one word for one thing on every screen. It holds no slogans and no names from the code.
- A button names its exact action, such as `재생목록 만들기`.
- Put no small label above a heading, and no zero in front of a number, as in `01`.
- Show that an action is unavailable by disabling it, not by explaining it.
- An error says in one Korean sentence what happened and what the person can do, never the raw text. Use `ErrorText` or `toastError`, which keep the raw text for copying, and add a row to `src/ui/error-text.ts` for a new cause.
- An empty state has an icon and a title. Add one sentence only when the title and the button do not say how to fill it. Add a button only when there is one obvious next step that is not already underway.
- While a first load runs, show skeletons in the places the items will take, never an empty state. Whatever is known already, such as a title or its tabs, shows at once. `skeleton.place` keeps the room from the start and fades in after 120 ms, so a fast read never flashes. A refresh shows progress on its own button only.

## Layout

- A control sits next to what it changes, and a whole row is its click target.
- The gap between two groups is larger than any gap inside them.
- Controls side by side have one height, and what is stacked shares one left edge.
- Text uses the width there is before it wraps or is cut. Give it no maximum width of its own, except the body of a post, whose lines stop at `60em`.
- Hover, selection and loading take no other space, so nothing shifts.
- Check a screen at the smallest window `src-tauri/tauri.conf.json` allows and at 1280 by 800. The first item of its main content shows whole without scrolling.

## Popover or dialog

- Use a popover for a short task that starts from one button and loses nothing when the user clicks away. Saving to a playlist is one.
- Use a dialog to confirm a deletion, for longer input with save and cancel, and for anything without a button to attach to, such as a step started from a menu.
- Ask first only when something is lost for good. Hiding a video or taking it out of a playlist happens right away, and the toast offers to undo it. Deleting a saved video asks too, since its files go for good after 7 days, and its toast still offers to undo it.
- A popover with more than one step swaps its page in place, with a back button. It never opens a second popover beside itself.

## Order

- Menus of a video keep one order. First getting it (multiview, playlist, download, chat), then its data (`노래 구간 분석`, what only the current screen offers) and `다른 곳에서 열기`, then the list itself (collaborators, hide, remove), then delete. Separate the groups with a line and skip empty ones. Every item has an icon.
- A menu keeps at the top what a person uses most. Rare actions of one kind share a submenu, which holds two items or more and opens without a delay. What deletes or removes for good comes last, after a line.
- An action that has run before says so in its name, such as `다시 다운로드` or `노래 구간 다시 분석`. Trying again after a failure is `다시 시도`.
- In the watch panel, floating buttons on top switch the view. Buttons at the bottom work on the content, such as adding, editing, or choosing its source. The chat keeps its bottom for the newest message, so its button floats under the tabs instead.
- The row under the watch title stays on one line. The channel name gets an ellipsis first. Only under 400 px does the channel take its own line. The tools keep the right end, so a button that comes later stands before them and moves none.
- A video in a list has no menu button. A right click opens its menu, and so do Shift+F10 and the Menu key on the focused card or row. It is the menu that the button on Watch opens, and never has an item of its own.
- Selection mode ends when its action succeeds, or with Esc. A failed or cancelled action keeps the selection. Ctrl+A in the mode chooses everything the list shows.

## Moving around

- Going back returns a screen to where it was scrolled to. A new screen starts at the top.
- The arrow keys, Home and End move between the cards of a grid.
- The focus mark shows once a key moves the focus, and goes with the next press. A text field draws it in its own style, and has no focus border or ring after a press, when the caret shows where typing goes. Every other control a key can reach has a whole mark, drawn inside where something would cut it.
- Toasts stand at the bottom right, and in fullscreen above the player's controls.

## Mouse

- A middle click starts scrolling over anything in a list, links included. It never opens a link.
- WebView's own menu opens only on text inputs and selected text, with its editing items. A development build opens the developer tools with F12.
- The mouse wheel eases. Touchpads, Ctrl, text inputs and reduced motion keep the browser's own scrolling.

## Motion

- Nothing a person does a hundred times a day animates, and neither does a keyboard shortcut. Everything else is in its place within 300 ms. A spring may take 200 ms more to come to rest there.
- Words never move because something animates. No animation scales or slides text. What holds words fades, and the plate behind them moves. Words move only with what a person drags, or when a list makes room.
- What a person moves, moves on a spring. `--spring-pop` passes its place a little, for what a press lets go of. `--spring-move` passes it less, for what slides. Only a part without words passes its place, such as a thumb or a highlight. `--spring-snap` never passes it, for sizes and for rows. Color and opacity take `--dur-*`, never a spring.
- The plate of a button sinks under a press at once and springs back when let go. Its label keeps its place and its size.
- A menu, a submenu, a list of options, and another page of a popover are there at once. A menu fades as it goes. A submenu goes at once.
- A popover and a dialog fade in while their glass grows a few pixels into place, away from the trigger or from the center. They leave where they stand, faster. A tooltip and a toast only fade.
- A page change keeps the page a person leaves until the next one has read what it first shows, for 150 ms at most, then cross-fades the two in `--dur-fast`. The sidebar marks the next page at once. Another tab or another search on the same page changes at once.
- A highlight that points at a changed row may fade for longer, in color only.
- Reduced motion removes movement and fades.
