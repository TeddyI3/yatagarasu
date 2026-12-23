# User-Centered Design Audit — Yatagarasu

| | |
|---|---|
| **Repository** | `TeddyI3/yatagarasu` |
| **Version / Commit** | `0.4.0` · `9a1515b` (`master`) |
| **Stack** | Tauri 2 (Rust) + Svelte 5 / Vite 8, on WebKitGTK 2.54 |
| **Goal** | Every section usable, accessible and consistent, measured on the running interface, with no function lost |
| **Date** | 2026-12-22 |

> The findings describe version 0.4.0. Those marked *Fixed* are fixed in 0.4.1, with the changes that come with this report (issues #9, #10, #11 and #12). Issue #12 was written for a finance app: transactions, budgets, savings and charts do not exist in Yatagarasu, and that part does not apply.

---

## 1. Summary

The audit found **67 problems**: 3 critical, 21 high, 29 medium, 14 low. **66 are fixed and verified**. One is kept on purpose, with the reason (section 11).

What mattered most:

1. **Two questions were never asked** (UX-01, UX-02). The warning about keys and tokens in a message, and the one before removing an account, counted as accepted without being shown. This affects every release from 0.3.1 to 0.4.0.
2. **A recipient could not be typed** (UX-03), and `Ctrl+Enter` pressed twice sent the message twice (UX-12).
3. **The list lost mail and its place** (UX-07, UX-08, UX-09, UX-10, UX-28): without a connection the saved mail disappeared, and with a message open the older mail could not be reached.
4. **Keys acted on the wrong thing** (UX-04, UX-05, UX-11, UX-14): on the message open before, on mail hidden behind the calendar, or while the user was only moving windows with Super.
5. **Received mail did not follow the theme** (UX-15, UX-16, UX-17), and an assistant that was not set up looked ready (UX-19).

| Measured on the same screens | 0.4.0 | Now |
|---|---|---|
| Texts of the app under the contrast WCAG asks for | 95, in 32 of 102 screens | 0 |
| Fields without a name for a screen reader | 66 | 0 |
| Labels cut | 68 | 0 |
| Controls under 24 px beside another one (month events apart) | 24 | 0 |
| Texts under 12 px | 1,336, down to 10 px | 832, all 11 px: keys, hours, initials |
| Rules broken in axe-core: WCAG A/AA, good practice | 5, 5 | 1, 1 |
| Sample emails with white areas in the dark theme | 12 of 12 | 0 |
| Width of the message in the smallest window, with the assistant open | 284 px, 0 | 376 px, 530 px |
| Presses of Tab to cross the message list | 29 | 1 |
| Requests at the end of the list without a connection | 54 in 3 seconds, without end | 4 at most |
| Interface tests that pass, of 296 | 57 | 296 |

---

## 2. Method

**Process.** The cycle of ISO 9241-210: who uses the app and for what, what each section must allow, evaluation of the running interface, correction, evaluation again.

**Criteria.** The ten questions of issue #12, answered with Nielsen's heuristics (N1–N10 below) and with WCAG 2.2, levels A and AA. A matter of taste is not a finding: each one names the rule it breaks and how to see it.

| | | | |
|---|---|---|---|
| **N1** Visibility of system status | **N2** Match with the real world | **N3** User control and freedom | **N4** Consistency and standards |
| **N5** Error prevention | **N6** Recognition rather than recall | **N7** Flexibility and efficiency | **N8** Aesthetic and minimalist design |
| **N9** Recognizing and recovering from errors | **N10** Help and documentation | | |

**Severity.**

| | |
|---|---|
| **Critical** | Data leaves or is destroyed without warning, or a main task cannot be done |
| **High** | A task fails, acts on the wrong thing or shows something false; or a WCAG A/AA failure that shuts people out |
| **Medium** | The task is done, but slowly, with a way round, or after a misunderstanding |
| **Low** | Seen, or met rarely, without stopping anyone |

**How it was measured.**

- *Every screen.* 51 situations of the interface, in the dark and light themes and in the engine the app uses on Linux, with a fake backend: contrast, names, cut labels, size of the targets, size of the text. Then in Italian, whose words are longer, and in the smallest window (940×560).
- *Behavior.* 92 tests that press keys and click: `npm run test:ui`, see the README. The same tests run on 0.4.0 give the “before”.
- *A real keyboard and mouse.* Super, Alt, the menus and the window of an event were also tried with events that go through the compositor, as from a desk. On 0.4.0 `Super+E`, `Super+Del` and `Super+L` moved two messages and flagged a third; now nothing is called and not a point of the screen changes.
- *A real mail server.* “Undo” was tried from the window of the real app to a Dovecot server on the same computer, made for the test.
- *An outside tool.* axe-core 4.14.1 on the same screens. It is not part of the repository.
- *The real app.* An isolated copy, with its own home folder, invented accounts and no network: questions before sending and removing, states of the assistant, 15 emails in both themes, start without a connection.

**What was not done.** No sessions with users and none with a screen reader (Orca): an inspection like this one finds many problems, not all. macOS and Windows were not tried. `npm run test:ui` reaches no mail server, and “Undo” was not tried on Gmail, which has its own search. Counts are those of one run: the calendar shows the hour of the day, and another run may differ by a few units.

---

## 3. Inventory

| Section | Parts | Situations examined |
|---|---|---|
| Navigation | rail with sections and accounts, sidebar with folders, colors of accounts and folders | several accounts, one account, folders not loaded, color menu |
| Message list | list, search, categories, selection, “Sort with AI” | full, empty, loading, not loaded, not up to date, results, no results, several messages selected |
| Reader | toolbar, conversation, attachments, reply | message, attachment, loading, not loaded, several selected, nothing open |
| Received mail | body of the message | 12 kinds of email for colors, 4 for height, “Original colors”, PDF |
| Composer | recipients, text, attachments, AI, drafts | reply, new, attachments, rewriting, AI not set up, closing |
| Assistant | first page, requests, answers | available, not set up, incomplete, without its program, without isolation, failed request |
| Calendar | day, week, month, calendars | each view, without a connection |
| Events | window of an event, editor | event, series, deletion, new event |
| Settings, Account | accounts, first start, Gmail and Outlook guides | saved account, first start, each guide |
| Settings, Assistant | providers, test, isolation, style | available, not set up, without its program |
| Settings, General | notifications, daemon, animations, shortcuts, remote content, updates, diagnostics | each, new version |
| Palette and menus | command palette, right-click menus, submenus | mail, calendar, message menu, color menu |
| Dialogs and notices | questions, link confirmation, notices, new version | safe link, suspect link, errors, new version |

---

## 4. Findings register

“UI” is a test of `tests/ui/run.mjs`; “all screens” is the measure of section 2. Evidence is of 0.4.0.

### Critical

| ID | Section · component | Finding and evidence | Kind | Principle | Improvement | Status · verified by |
|---|---|---|---|---|---|---|
| **UX-01** | Composer, assistant drafts · warning about secrets | A message with a private key or a token left without the warning written for it (AUD-003). The question used `confirm()`, which the dialog plugin replaces with an asynchronous function: its promise always counted as “yes”. With an AWS key in the text, `Ctrl+Enter` called `send_message` at once. In every release from 0.3.1 to 0.4.0. | Functional bug | N5 | The app asks in its own window (`app.ask`), and sending waits for the answer | Fixed · UI “a text with a secret is not sent before asking”; unit “no native confirm(), alert() or prompt()”; real app |
| **UX-02** | Settings, Account · “Remove account” | The account, its saved mail and its password were removed at the first click, for the same reason. Same releases. | Functional bug | N5, N3 | A question that names the account, with the focus on “Cancel” | Fixed · UI “an account is not removed at the first click”; real app |
| **UX-03** | Composer · recipients | After the first letter the cursor jumped to the text of the message: typing `mara@example.net` left “m” in “To” and “ara@example.net” in the text. | Functional bug | N3, N4 | The field keeps the cursor | Fixed · UI “a recipient can be typed” |

### High

| ID | Section · component | Finding and evidence | Kind | Principle | Improvement | Status · verified by |
|---|---|---|---|---|---|---|
| **UX-04** | Message list · keys while a message loads | `↓` and then `E` archived the message open before, not the one just chosen. | Functional bug | N5, N1 | Keys and toolbar act on the chosen message, even while it loads | Fixed · UI “keys act on the message chosen, even while it loads” |
| **UX-05** | Whole app · Super and Alt (issue #10) | `Super+E`, `Super+Del`, `Super+L`, and the same with Alt, archived, deleted and flagged the open message. WebKitGTK reports Super as an ordinary key and never sets `metaKey`. | Functional bug | N5; WCAG 2.1.4 | Super is followed key by key (`keys.ts`); Super and Alt are never for the app | Fixed · UI “Super and Alt are not for the app, alone or with a letter”; `keys.test.ts`; real keyboard |
| **UX-06** | Reader · message that does not open | The message open before stayed on the screen, under the new selection. | Usability | N9, N1 | The reason in its place, with “Try again” | Fixed · UI “a message that does not load says so, with no other in its place” |
| **UX-07** | Message list · folder opened for the first time | It showed the messages of the folder before under its own title, while loading and after a failure. | Functional bug | N1 | Empty while it loads, then the messages or the reason | Fixed · UI “a folder never opened does not show the mail of the one before” |
| **UX-08** | Message list · without a connection | In “All Inboxes” the saved mail of an account that did not answer disappeared. With no account answering: “0 messages, 4 unread” and “All caught up”. | Functional bug | N1, N9 | The saved mail stays; a line says that it is not up to date, for which accounts, with “Try again” | Fixed · UI “without a connection the saved mail stays…”, “of two accounts…”; real app offline |
| **UX-09** | Message list · scrolling with a message open | The list went back to the open message at every new page. After four pages it was still 38 px from the top: older mail could not be reached. | Functional bug | N3 | The chosen message is brought into view when it is chosen, not at every change | Fixed · UI “a long list keeps its place, with a message open” |
| **UX-10** | Message list · new mail while scrolled down | New mail, or “Refresh”, took the list back to its first page: from 229 rows loaded to 45. | Functional bug | N3 | The place and the loaded rows are kept | Fixed · same test |
| **UX-11** | Calendar · keys on an event | `Del` deleted the event from the server at once. `Enter` opened the editor and saved it with the same key press (`calendar_update`), before it could be seen. | Functional bug | N5, N4 | `Del` asks, and for a series offers the choice; `Enter` opens the editor | Fixed · UI “events: Enter edits, Del asks, a series offers the choice” |
| **UX-12** | Composer · sending twice | `Ctrl+Enter` pressed twice sent the message twice. | Functional bug | N5 | Nothing more is sent until the first sending ends | Fixed · UI “Ctrl+Enter twice sends once” |
| **UX-13** | Composer, event editor · closing | A message with only a recipient, and an event being written, were thrown away without a question. | Usability | N5, N3 | Closing asks when something would be lost | Fixed · UI “a message with only a recipient is not lost”, “an event being written is not lost” |
| **UX-14** | Command palette · in the calendar | It listed and ran the commands of the mail message left open behind the calendar. | Functional bug | N1, N4 | The palette has the commands of the section on the screen | Fixed · UI “the palette in the calendar has the commands of the calendar” |
| **UX-15** | Received mail · dark theme (issue #9) | All 12 sample emails had white or very light areas in the dark theme. There was also a white sheet while pictures loaded, and white gutters beside the scrollbars. | Visual | N4, N8 | The email lies on the card of the app; its colors are rewritten by role and keep their hue (`mailstyle.ts`); “Original colors” shows the sender's | Fixed · UI “mail …: no white, readable, fits” ×12, by pixel; real app, 15 emails |
| **UX-16** | Received mail · text (issue #9) | Dark theme: `hsl()` colors were not recognized (1.09:1), light text ended on light gradients. Light theme: emails with their dark ground on `<body>` lost it (text at 1.05:1). | Accessibility | WCAG 1.4.3 (AA) | Every CSS color form is read; the ground on `<body>` is kept | Fixed · UI “mail …: readable”; `mailstyle.test.ts`; real app |
| **UX-17** | Received mail · height of the frame | Emails sized on the window (`100vh`) made their frame grow without end: 224 → 2336 px in less than a second. Others got 200 or 480 px whatever they contained. | Functional bug | N8 | The frame follows the content, not the page | Fixed · UI “the frame is as tall as the email, and stays so” ×4; real app |
| **UX-18** | Reader · narrow windows | In the smallest window (940 px) the message had 284 px, and 0 with the assistant open. | Usability | N8; WCAG 1.4.10 (AA) | The panes give room to the message: 376 px, and 530 with the assistant, which takes the place of the sidebar and then of the list | Fixed · UI “the message has room at every width, also with the assistant” |
| **UX-19** | Assistant · not set up (issue #11) | An empty menu over a chat that looked ready. Nothing said that a provider was needed until a request failed. | Usability | N1, N10 | A first page that explains what is needed, with a button that opens that part of the settings | Fixed · UI “assistant not set up…”, “a provider is added, tested, saved, and then used”; real app |
| **UX-20** | Assistant · providers that cannot work (issue #11) | A provider without its program, command, folder or isolation looked like one that works. | Usability | N1, N9 | Four states read from the real configuration, in the assistant and in the settings: available, not configured, incomplete, unavailable, each with its reason | Fixed · UI “assistant …: says it, and leads to the settings” ×4; `aistate.test.ts`; Rust tests; real app |
| **UX-21** | Whole app · contrast | 95 weak texts in 32 of 102 screens: placeholders 2.03:1, the title “Assistant” 2.06:1, all-day events 2.69:1, “text only” 2.73:1, the number of today 3.2:1, initials 3.65:1. | Accessibility | WCAG 1.4.3 (AA) | Tokens corrected in `app.css`; text on colors chosen by the user is black or white, whichever reads better (`ink.ts`) | Fixed · all screens: 0; `ink.test.ts` |
| **UX-22** | Forms · names of the fields | 66 fields without a name, of 10 kinds: text of the message, question to the assistant, port, security, signature, name, command and folders of a provider, Microsoft client ID, AI instruction. | Accessibility | WCAG 4.1.2, 1.3.1 (A) | Every field has a label or a name | Fixed · all screens: 0; axe-core |
| **UX-23** | Windows · focus | The focus did not enter the composer, the settings and the event editor when they opened. Tab left the composer after 6 presses, the settings after 1, the palette after 2, for the window behind. Closing did not give it back. | Accessibility | WCAG 2.4.3 (A) | One module for every window (`dialog.ts`): the focus goes in, stays, comes back | Fixed · UI “…: focus goes in, stays, and comes back” ×4 |
| **UX-24** | Menus · submenus | “Move to”, “Export” and the colors opened only with the mouse. | Accessibility | WCAG 2.1.1 (A) | Arrows, Home, End, first letter, Enter, Esc | Fixed · UI “a menu by keyboard: submenu, back, choice” |

### Medium

| ID | Section · component | Finding and evidence | Kind | Principle | Improvement | Status · verified by |
|---|---|---|---|---|---|---|
| **UX-25** | Message list · Tab | 29 presses of Tab to cross the list, one for each row. | Accessibility | N7; WCAG 2.4.3 (A) | One stop; the arrows, Home and End move inside | Fixed · UI “the list is one stop for Tab, and the arrows move the focus” |
| **UX-26** | Message list · “All caught up” | It appeared when the list could not be loaded, and at the first start while the mail was still arriving. | Usability | N1, N9 | The reason with “Try again”; a spinner while loading | Fixed · UI “a list that does not load says why…”, “at the first start the mail is on its way, not absent” |
| **UX-27** | Message list · end of the list without a connection | 54 requests in 3 seconds, without end and without a notice. | Performance | N1 | It stops at the first failure and says so | Fixed · UI “at the end of the list, a server that does not answer is not asked without end” |
| **UX-28** | Message list · after archiving | The next page of “All Inboxes” skipped as many messages as had been archived: 192 of 196. | Functional bug | N1 | The next page starts from the rows really there | Fixed · UI “no message is skipped further down after some are archived” |
| **UX-29** | Message list · mail that arrives while a page loads | It was not shown until the next change. | Functional bug | N1 | The change waits for the page, then is read | Fixed · UI “mail that arrives while the next page is loading is not missed” |
| **UX-30** | Message list · `Page Down` | It worked once: the row with the focus left the page and took the keyboard with it. | Functional bug | N7; WCAG 2.1.1 (A) | The focus passes to the list | Fixed · UI “Page Down goes on down the list, more than once” |
| **UX-31** | Reader · reading with the keyboard | A long message could not be scrolled from the list, and was more than 30 presses of Tab away. | Usability | N7 | `Space` and `Shift+Space` read on from the list; the message is 8 presses of Tab away | Fixed · UI “Space reads on in the open message, from the list” |
| **UX-32** | Whole app · one-letter shortcuts | `E`, `U`, `L`, `V`, `J`, `K`, and `T`, `D`, `W`, `M` in the calendar, could not be turned off: dictating a sentence could archive mail. | Accessibility | WCAG 2.1.4 (A) | Settings → General → “One-letter shortcuts”; menus and tooltips follow | Fixed · UI “one-letter shortcuts can be turned off, the others stay” |
| **UX-33** | Notices · several errors together | Of the errors of several accounts only the last could be read. | Usability | N9 | One notice, one line for each account | Fixed · UI “without a connection the saved mail stays…” |
| **UX-34** | Notices · position | For up to 7 seconds an error covered “Save”, “Verify” and the buttons of the event editor. | Usability | N3 | The notice moves above the buttons of the window in front | Fixed · UI “an error does not cover the buttons of the window in front” |
| **UX-35** | New version · notice | It covered “Show diagnostics” and “Save” in the settings. | Usability | N3 | In the settings it is in its own row; with another window open it waits. A message being written must be sent or saved first | Fixed · UI “a new version waits behind the windows, and in the settings is within reach” |
| **UX-36** | Window of an event · size | With the guests open it went beyond the bottom of a small window. | Visual | N8; WCAG 1.4.10 (AA) | It stays inside when it grows and when the window shrinks | Fixed · UI “the window of an event stays inside the app, also when it grows” |
| **UX-37** | Assistant · two entries, two names (issue #10) | One entry in the sidebar and one above the message; in the settings it was called “Intelligence”. | Workflow | N4, N8 | One entry, in the toolbar of the message, and one name | Fixed · UI “the assistant has one entry, in the toolbar of the message” |
| **UX-38** | Whole app · focus ring (issue #10) | Super pressed alone lit the ring of the last button clicked, and the ring was cut on one side. | Visual | N8; WCAG 2.4.7 (AA) | After a click the ring waits for a key that is for the app | Fixed · UI “Super and Alt are not for the app, alone or with a letter” (no pixel changes) |
| **UX-39** | Assistant · failed request (issue #11) | The error had no way on. | Usability | N9 | “Try again” and “Settings”; a program that wants a sign-in is recognized | Fixed · UI “a failed request: why, again, or the settings”; real app |
| **UX-40** | Settings, Assistant · closing | Changes to the providers were lost without a question. | Usability | N5 | Closing asks | Fixed · UI “the settings tell the state of each provider, and ask before losing changes” |
| **UX-41** | Calendar · month in a low window | At 1100×560 px a day with several events cut them, and nothing said that there were more. | Visual | N1 | As many events as fit, then “+2 more” | Fixed · UI “a day of the month shows its events whole, or says how many more” |
| **UX-42** | Menus · long submenus | The wheel closed the list of folders instead of scrolling it. | Functional bug | N3 | It scrolls | Fixed · UI “a long submenu scrolls with the wheel” |
| **UX-43** | Received mail · wide newsletters | Margins of 5 and −161 px, with sideways scrolling. | Visual | N8; WCAG 1.4.10 (AA) | Fitted to the width, equal margins | Fixed · UI “a wide newsletter keeps the same margin on both sides” |
| **UX-44** | Whole app · small targets | 24 controls of 8 kinds under 24 px with another one beside them: guests of an event, “Password / OAuth2”, choice of the provider, “Remove” on an attachment. | Accessibility | WCAG 2.5.8 (AA) | 24 px | Fixed · all screens: 0 (month events apart, see below) |
| **UX-45** | Reader · labels of the toolbar | 68 labels cut in 16 screens: “Archive” needs 40 px and had 28. | Visual | N6 | Where the labels do not fit, icons with a name | Fixed · all screens: 0, in English and in Italian |
| **UX-46** | Menus of sender and provider · focus | They took the focus without showing it. | Accessibility | WCAG 2.4.7 (AA) | The same ring as everywhere | Fixed · looked at |
| **UX-47** | Boxes and radio buttons · off | Off, they were drawn at 1.5 to 1.9:1 in both themes: that another provider could be chosen as the default was hard to see. | Accessibility | N6; WCAG 1.4.11 (AA) | An edge of 4.8:1 or more | Fixed · all screens, by pixel; UI “a box that is off keeps its edge…” |
| **UX-48** | Sidebar · folders and calendars not read | A spinner without end. | Usability | N1 | “Folders not loaded”, “No calendars” | Fixed · UI “a list that does not load says why, and tries again” |
| **UX-49** | Calendar · hours of a week without events | They could not be scrolled with the keyboard. | Accessibility | WCAG 2.1.1 (A) | The hours are a stop for Tab | Fixed · axe-core |
| **UX-50** | Message list, reader · undo | Archive and delete have no “Undo”. The message can be taken back from Archive or Trash. | Usability | N3 | A notice with “Undo” for 8 seconds, and `Ctrl+Z`. The messages are found again by Message-ID; up to 100 at a time | Fixed · UI “an archived message comes back…” and two more; real app; `cargo test` on a mail server |
| **UX-51** | Whole app · size of the text | The app had no zoom of its own: text grew only with the scale of the desktop. | Accessibility | WCAG 1.4.4 (AA) | `Ctrl` with `+`, `-` and `0`, and in the settings: 80 to 200 %, as far as the window has room. 200 % needs 1880×1120, the window as it opens reaches 125 % | Fixed · UI “Ctrl with +, - and 0…”, “the zoom stops where…”; real app |
| **UX-52** | Fields · edge | The edge was at about 1.5:1; WCAG asks 3:1 where nothing else marks the field. Lists did not draw it at all. | Accessibility | WCAG 1.4.11 (AA) | One color for the edge of every field (`--field-edge`), 3:1 or more in both themes | Fixed · all screens, by pixel |
| **UX-66** | Every window · `Shift+Tab` | WebKitGTK calls it “Unidentified”: not recognized, it left the window for what is behind, and did not show the ring. Found while testing UX-63. | Accessibility | WCAG 2.4.3 (A) | It is known by its position (`isTab`) | Fixed · UI “focus goes in, stays…”, now backwards too |

### Low

| ID | Section · component | Finding and evidence | Kind | Principle | Improvement | Status · verified by |
|---|---|---|---|---|---|---|
| **UX-53** | Composer · no recipient | The error was shown, but the cursor stayed in the text. | Usability | N9 | The cursor goes to “To” | Fixed · UI “a message for nobody is not sent…” |
| **UX-54** | Message list · what changes, in words | The number of results of a search was not announced to a screen reader, and while typing it was the number of messages of the folder. | Accessibility | WCAG 4.1.3 (AA) | A live region: results, “Not up to date”. The count changes when the results are there | Fixed · UI “a search counts its results when it has them, also in words” |
| **UX-55** | Message list · title | In a narrow list the name of the mailbox was cut, the count was not. | Visual | N6 | The count gives way first | Fixed · UI “in a narrow list the count gives way before the name of the mailbox” |
| **UX-56** | Accounts · color | One color in the rail and another in the settings. | Visual | N4, N6 | One function for every place (`app.markOf`) | Fixed · UI “an account has the same color in the rail and in the settings” |
| **UX-57** | Italian · “Archivio” on the button that archives | The name of the folder on an action. | Usability | N2 | “Archivia”: the catalog can now tell a verb from a noun | Fixed · UI “the button archives, the folder is the archive” |
| **UX-58** | Whole app · small text | 1,336 texts under 12 px, down to 10 px. | Visual | N8 | 12 px or more; 11 px only for keys, hours and initials | Fixed · all screens: none under 11 px |
| **UX-59** | Icons · “Sort with AI” and assistant | The same icon for two functions. | Visual | N4 | Sorting has its own | Fixed · looked at |
| **UX-60** | Small defects of form | “in progress” out of line; a missing space and visible backticks in the notes about providers; the banner for remote content without its ground in the dark theme. | Visual | N8 | Corrected | Fixed · looked at |
| **UX-61** | Structure of the page | The list was outside every landmark, menu items outside a menu, the window of an event skipped a heading level, a `form` had the role of a dialog. | Accessibility | WCAG 1.3.1 (A) | Corrected | Fixed · axe-core |
| **UX-62** | Account form · purpose of the fields | Name, email, user and password did not declare it. | Accessibility | WCAG 1.3.5 (AA) | `autocomplete` | Fixed · read in the code |
| **UX-63** | Notices · “Close” with a window open | Tab did not reach it. | Accessibility | WCAG 2.1.1 (A) | Tab goes from the window to the notice and back; closed, it gives the focus back | Fixed · UI “Tab reaches a notice…” |
| **UX-64** | Command palette · notices | An error could cover the last entries for up to 9 seconds. | Visual | N8 | The palette ends above the notice | Fixed · UI “a notice does not cover the palette” |
| **UX-65** | Calendar · events of the month | They are 19 px high, so that four fit in a day. The day view has them large. | Accessibility | WCAG 2.5.8 (AA) | — | Kept on purpose |
| **UX-67** | Command palette · mouse at rest | With the arrows, the list scrolls under the mouse, and the entry under it took the choice. Found while testing UX-64. | Functional bug | N5 | Only a mouse that moves chooses | Fixed · UI “a notice does not cover the palette” |

---

## 5. Each section against each criterion

The numbers are those of the register; a dash means that nothing was found. UX-21, UX-51, UX-58 concern every section and are not repeated.

| Section | Status | Real world | Control | Consistency | Prevention | Recognition | Efficiency | Minimalism | Recovery | Accessibility |
|---|---|---|---|---|---|---|---|---|---|---|
| Navigation | 48 | – | – | 37, 56 | – | 56 | – | 18, 37, 38 | – | 18, 24, 38 |
| Message list | 04, 07, 08, 26, 27, 28, 29, 33 | – | 09, 10, 50 | 59 | 04, 05, 32 | 55 | 25, 30, 31 | 38 | 08, 26, 33 | 05, 24, 25, 30, 31, 32, 38, 54, 61 |
| Reader | 04, 06 | 57 | 50 | – | 04, 05, 32 | 45 | 31 | 18, 38, 60 | 06 | 05, 18, 31, 32, 38 |
| Received mail | 17 | – | – | 15 | – | – | – | 15, 17, 43 | – | 16 |
| Composer | – | – | 13, 23 | 03 | 01, 12, 13 | – | 03 | – | 01, 53 | 22, 23, 44, 46, 52 |
| Assistant | 19, 20 | – | – | 37, 59 | 01 | – | – | 18, 37 | 01, 19, 20, 39 | 18, 22, 46 |
| Calendar | 14, 41, 48 | – | – | 11, 14 | 05, 11, 32 | – | – | 41 | – | 05, 32, 49, 65 |
| Events | – | – | 13, 23, 34 | 11 | 11, 13 | 47 | – | 36, 60 | – | 23, 44, 47, 52, 61 |
| Settings, Account | – | – | 02, 23, 34 | 56 | 02 | 56 | – | – | – | 22, 23, 44, 52, 62 |
| Settings, Assistant | 20 | – | 23, 34 | 37 | 40 | 47 | – | 37, 60 | 20 | 22, 23, 44, 47, 52 |
| Settings, General | – | – | 23, 35 | – | 32 | 47 | – | – | – | 23, 32, 47 |
| Palette and menus | 14 | – | 23, 42 | 14 | 67 | – | – | 64 | – | 23, 24 |
| Dialogs and notices | 33 | – | 02, 23, 34, 35 | – | 01, 02 | – | – | 64 | 01, 33 | 23, 63, 66 |

---

## 6. Root causes

1. **A browser function that was no longer itself.** The dialog plugin replaces `window.confirm` with a function that returns a promise. A promise is always true, so every `if (confirm(…))` went on (UX-01, UX-02).
2. **Every window managed the keyboard on its own**: where the focus goes, what Tab and Esc do, who gets a key (UX-23, UX-24, UX-14, UX-11).
3. **Keys were read without asking whom they are for.** WebKitGTK does not report Super as a modifier, so a shortcut of the window manager looked like a letter (UX-05, UX-38, UX-32).
4. **The list did not know which list it was.** Another folder, a new page and new mail took the same path, and one error erased the other accounts (UX-07, UX-08, UX-09, UX-10, UX-27, UX-28, UX-29).
5. **“Empty” stood for many states**: loading, failed, not configured (UX-26, UX-19, UX-20, UX-48).
6. **Emails were colored by exceptions**, not by the role of each color, and their height was measured on the page instead of on the content (UX-15, UX-16, UX-17, UX-43).
7. **Colors and sizes written in the components**, outside the tokens (UX-21, UX-58, UX-56).
8. **Nothing tried the interface by itself.** The tests covered the backend, the translations and the state of the sidebar: none of this could be seen before a release.

---

## 7. What changed

### Shared pieces

| Piece | What it does | Used by |
|---|---|---|
| `src/lib/dialog.ts` | `modal`, `layer`: focus in, kept, given back. `offButtons`: a notice never covers the window in front, and Tab reaches it | composer, settings, palette, event window and editor, link confirmation, questions, notices |
| `app.ask()` + `Confirm.svelte` | the only way to ask a question; `tests/dialogs.test.ts` forbids `confirm()`, `alert()` and `prompt()` | removals, secrets, unsaved changes, events |
| `src/lib/keys.ts` | `press()`: whether a key is for the app, alone or with Ctrl; follows Super, knows `Shift+Tab` | every handler of keys |
| `src/lib/aistate.ts`, `AiSetup.svelte` | the four states of the assistant, and what to do in each | assistant, composer, “Sort with AI”, settings |
| `src/lib/mailstyle.ts` | the colors of an email in the dark theme, by role | received mail |
| `src/lib/ink.ts`, `app.markOf()` | what can be read on any color; the color of an account | rail, settings, list, calendar |
| `src/lib/zoom.ts` | sizes, and how far a window has room | whole app |
| `t("verb\|Archive")` | one English word with two translations | buttons and menus |

### Design system

- Colors: gradient and text of the assistant at 4.5:1 or more, text on the accent color of the dark theme, placeholders, edges of fields, boxes and radio buttons, dangerous buttons.
- Text: 12 px or more; 11 px only for keys, hours and initials.
- Focus: one ring everywhere, that waits for the keyboard after a click.
- Palette, spacing, radii and shadows are those of the 0.4.0 design.

### Backend

- New command `ai_status`: for each saved provider, whether it can work and why not. It runs nothing, and answers only for saved providers, so that a page cannot ask about files of the computer.
- `get_config` no longer sends `aiAuto`, which nothing uses.
- New command `undo_move`: puts back messages just moved, at most 100, found by Message-ID in the folder they went to.
- One more permission for the page: `core:webview:allow-set-webview-zoom`.
- Calendar, configuration, sending and the rest of mail are as they were.

---

## 8. Accessibility

WCAG 2.2, levels A and AA, for the criteria that concern this app.

| Criterion | Level | 0.4.0 | Now |
|---|---|---|---|
| 1.1.1 Non-text content | A | met | met |
| 1.3.1 Info and relationships | A | UX-61, UX-22 | met |
| 1.3.5 Identify input purpose | AA | UX-62 | met |
| 1.4.1 Use of color | A | met | met: unread, category and account are also said in words |
| 1.4.3 Contrast | AA | 95 texts, worst 2.03:1 | met. In the light theme an email keeps the colors of its sender |
| 1.4.4 Resize text | AA | not met | met in a window of 1880×1120 or more, up to 200 %; a smaller one has less room (UX-51) |
| 1.4.10 Reflow | AA | UX-18, UX-43, UX-36 | nothing cut or out of reach in the smallest window, 940×560. Not evaluated at 320 px: the window cannot be that narrow |
| 1.4.11 Non-text contrast | AA | UX-47, UX-52 | met: fields 3:1 or more, boxes, radio buttons and focus ring 4.8:1 or more |
| 2.1.1 Keyboard | A | UX-24, UX-30, UX-49, UX-63 | met |
| 2.1.2 No keyboard trap | A | met | met: Esc leaves every window |
| 2.1.4 Character key shortcuts | A | UX-05, UX-32 | met |
| 2.2.1 Timing | A | notices went away with no way to keep them | met: they stay while the pointer or the focus is on them, and errors are kept in the diagnostics |
| 2.4.3 Focus order | A | UX-23, UX-25, UX-66 | met |
| 2.4.7 Focus visible | AA | UX-46 | met |
| 2.4.11 Focus not obscured | AA | UX-34, UX-64 | met |
| 2.5.3 Label in name | A | met | met |
| 2.5.7 Dragging | AA | met: files are dropped or chosen | met |
| 2.5.8 Target size | AA | 24 controls | met, except the events of the month (UX-65) |
| 3.1.1 Language | A | met | met |
| 3.2.4 Consistent identification | AA | UX-37 | met |
| 3.3.1–3.3.4 Errors in forms | A, AA | UX-02, UX-53 | met |
| 4.1.2 Name, role, value | A | 66 fields | met |
| 4.1.3 Status messages | AA | UX-54 | met |

“Met” means that the checks of section 2 found nothing against it. It is not a certification, and a session with a screen reader is still to be done.

Animations follow “reduce motion” of the system, and can be reduced in the settings: this was already so.

---

## 9. Window sizes

The window opens at 1320×840 and goes down to 940×560. Every screen was tried at both sizes, in English at the first and in Italian at both: nothing is cut, and nothing is out of the window without a way to scroll to it.

| Width | Message in 0.4.0 | with the assistant | Message now | with the assistant |
|---|---|---|---|---|
| 940 | 284 px | 0 px | 376 px | 530 px |
| 1320 | 572 px | 226 px | 572 px | 564 px |

With the assistant open the message never has less than 480 px: first the sidebar makes way (under 1520 px), then the list (under 1200 px). `Ctrl+B` and `Ctrl+F` bring them back.

---

## 10. Main tasks

| Task | Before | Now |
|---|---|---|
| Read new mail with the keyboard | `↓`, then more than 30 presses of Tab to scroll a long message | `↓`, then `Space` |
| Find an old message | The list stopped at the first page if a message was open | It goes on, and keeps its place when new mail arrives |
| Read without a connection | Saved mail disappeared from “All Inboxes” | It stays, and the list says that it is not up to date |
| Write and send | The recipient had to be pasted; two presses sent twice; secrets left without a question | Typed; sent once; a question before a key or a token leaves |
| Put mail in order | `E` could archive another message; submenus only with the mouse; a mistake was repaired from the other folder | The chosen message; every menu with the keyboard; “Undo” |
| Set up the assistant | Find “Intelligence” in the settings, with nothing pointing there | “Assistant” explains and leads there; a program already installed is added with one click |
| Understand why the assistant fails | A failed request, then the raw error | The state before asking; the reason, “Try again”, “Settings” |
| Change or delete an event | `Enter` saved it unseen, `Del` deleted it at once | `Enter` opens it, `Del` asks |
| Remove an account | One click | One click and a question |

Nothing is done automatically that was not before: every added step is a question before an action that cannot be undone.

---

## 11. Remaining problems and proposals

| ID | Severity | What remains | Why |
|---|---|---|---|
| **UX-65** | Low | Calendar · events of the month. They are 19 px high, so that four fit in a day. | Kept on purpose: the day view has them large |

Suggested next, in this order: a session with Orca and one with two or three people who do not know the app; “Undo” on a Gmail account; a try on macOS.

---

## 12. Tests

| | Result |
|---|---|
| `npm run test:ui` (new) | 296 of 296. On 0.4.0: 57 pass, 239 fail, partly because they look for things that 0.4.0 does not have |
| `npm test` | 39 of 39; 31 are new |
| `cargo test` | 81 pass; 9 need mail servers, AI programs, real calendars or a screen: of these, the one for moving mail was run, on Dovecot |
| `npm run check` | no errors, no warnings |
| axe-core 4.14.1, 102 screens, before UX-50 to UX-52, UX-63, UX-64, UX-66 and UX-67 were fixed | UX-65, and the right-click menus outside the landmarks, as pop-up menus are |
| Real app, isolated | every check of section 2 as expected; no error in the page |

No test was removed or made weaker. For the visual side the tests read the pixels of the window (white areas, color of the card, what changes when Super is pressed) and compare no images: fonts and engine differ from one computer to another. `node tests/ui/shots.mjs` photographs every screen for a comparison by eye.

---

## 13. Found and resolved

| Severity | Found | Fixed | Kept on purpose |
|---|---|---|---|
| Critical | 3 | 3 | – |
| High | 21 | 21 | – |
| Medium | 29 | 29 | – |
| Low | 14 | 13 | 1 |
| **Total** | **67** | **66** | **1** |

| Kind | Found | Fixed |
|---|---|---|
| Accessibility | 19 | 18 |
| Functional bug | 18 | 18 |
| Usability | 16 | 16 |
| Visual | 12 | 12 |
| Performance | 1 | 1 |
| Workflow | 1 | 1 |
