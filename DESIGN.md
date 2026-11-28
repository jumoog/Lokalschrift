---
name: Lokalschrift
description: Local German dictation and meeting transcripts for Windows, as a quiet tool.
colors:
  recording-red: "#e5484d"
  busy-amber: "#f5a524"
  ready-green: "#3e9b6e"
  link-blue-dark: "#5aaaff"
  link-blue-light: "#009bff"
  selection-dark: "#005c80"
  selection-light: "#90d1ff"
  selection-text-dark: "#c0deff"
  selection-text-light: "#00537d"
  panel-dark: "#1b1b1b"
  panel-light: "#f8f8f8"
  field-dark: "#0a0a0a"
  field-light: "#ffffff"
  button-dark: "#323232"
  button-light: "#e6e6e6"
  button-hover-dark: "#404040"
  button-hover-light: "#dcdcdc"
  button-pressed-dark: "#4a4a4a"
  button-pressed-light: "#d0d0d0"
  line-dark: "#3c3c3c"
  line-light: "#bebebe"
  text-dark: "#8c8c8c"
  text-light: "#505050"
  button-text-dark: "#d7d7d7"
  button-text-light: "#3c3c3c"
  strong-dark: "#ffffff"
  strong-light: "#000000"
  quiet-gray-dark: "#a0a0a0"
  quiet-gray-light: "#6e6e6e"
  hint-dark: "#7c7c7c"
  hint-light: "#707070"
  outline-dark: "#6e6e6e"
  outline-light: "#8c8c8c"
  indicator-black: "#18181b"
  speaker-blue-dark: "#6cb6ff"
  speaker-green-dark: "#8ddb8c"
  speaker-orange-dark: "#f69d50"
  speaker-lilac-dark: "#dcbdfb"
  speaker-coral-dark: "#f47067"
  speaker-teal-dark: "#39c5cf"
  speaker-yellow-dark: "#e0c95c"
  speaker-pink-dark: "#ff9bce"
  speaker-blue-light: "#006eda"
  speaker-green-light: "#228221"
  speaker-orange-light: "#b15709"
  speaker-lilac-light: "#973bf3"
  speaker-coral-light: "#dd1d10"
  speaker-teal-light: "#207c82"
  speaker-yellow-light: "#837019"
  speaker-pink-light: "#db0070"
typography:
  section-heading:
    fontFamily: "Ubuntu, sans-serif"
    fontSize: "16px"
    fontWeight: 300
  body:
    fontFamily: "Ubuntu, sans-serif"
    fontSize: "13px"
    fontWeight: 300
  label:
    fontFamily: "Ubuntu, sans-serif"
    fontSize: "13px"
    fontWeight: 300
  indicator:
    fontFamily: "Segoe UI, sans-serif"
    fontSize: "14px"
    fontWeight: 400
rounded:
  checkbox: "3px"
  control: "6px"
  surface: "6px"
  pill: "9999px"
spacing:
  hairline: "2px"
  small: "4px"
  line: "6px"
  item: "8px"
  page: "16px"
  group: "20px"
  grid-column: "24px"
components:
  button-dark:
    backgroundColor: "{colors.button-dark}"
    textColor: "{colors.button-text-dark}"
    rounded: "{rounded.control}"
    padding: "0 8px"
    height: "20px"
    typography: "{typography.label}"
  button-dark-hover:
    backgroundColor: "{colors.button-hover-dark}"
    textColor: "{colors.strong-dark}"
  button-dark-pressed:
    backgroundColor: "{colors.button-pressed-dark}"
  button-light:
    backgroundColor: "{colors.button-light}"
    textColor: "{colors.button-text-light}"
    rounded: "{rounded.control}"
    padding: "0 8px"
    height: "20px"
    typography: "{typography.label}"
  button-light-hover:
    backgroundColor: "{colors.button-hover-light}"
    textColor: "{colors.strong-light}"
  button-light-pressed:
    backgroundColor: "{colors.button-pressed-light}"
  button-small:
    padding: "0 4px"
    height: "20px"
    rounded: "{rounded.control}"
  tab-dark:
    textColor: "{colors.text-dark}"
    rounded: "{rounded.control}"
    padding: "1px 4px"
  tab-selected-dark:
    backgroundColor: "{colors.selection-dark}"
    textColor: "{colors.selection-text-dark}"
    rounded: "{rounded.control}"
    padding: "1px 4px"
  tab-light:
    textColor: "{colors.text-light}"
    rounded: "{rounded.control}"
    padding: "1px 4px"
  tab-selected-light:
    backgroundColor: "{colors.selection-light}"
    textColor: "{colors.selection-text-light}"
    rounded: "{rounded.control}"
    padding: "1px 4px"
  input-dark:
    backgroundColor: "{colors.field-dark}"
    textColor: "{colors.button-text-dark}"
    rounded: "{rounded.control}"
    padding: "0 4px"
    height: "20px"
  input-light:
    backgroundColor: "{colors.field-light}"
    textColor: "{colors.button-text-light}"
    rounded: "{rounded.control}"
    padding: "0 4px"
    height: "20px"
  checkbox-dark:
    backgroundColor: "{colors.field-dark}"
    textColor: "{colors.strong-dark}"
    rounded: "{rounded.checkbox}"
    size: "14px"
  checkbox-light:
    backgroundColor: "{colors.field-light}"
    textColor: "{colors.strong-light}"
    rounded: "{rounded.checkbox}"
    size: "14px"
  dropdown-dark:
    backgroundColor: "{colors.button-dark}"
    textColor: "{colors.button-text-dark}"
    rounded: "{rounded.control}"
    padding: "0 4px 0 8px"
    height: "20px"
  menu-dark:
    backgroundColor: "{colors.panel-dark}"
    rounded: "{rounded.surface}"
    padding: "4px"
  link-dark:
    textColor: "{colors.link-blue-dark}"
    typography: "{typography.body}"
  link-light:
    textColor: "{colors.link-blue-light}"
    typography: "{typography.body}"
  dialog-dark:
    backgroundColor: "{colors.panel-dark}"
    textColor: "{colors.text-dark}"
    rounded: "{rounded.surface}"
    padding: "8px"
    width: "460px"
  dialog-light:
    backgroundColor: "{colors.panel-light}"
    textColor: "{colors.text-light}"
    rounded: "{rounded.surface}"
    padding: "8px"
    width: "460px"
  recording-indicator:
    backgroundColor: "{colors.indicator-black}"
    textColor: "#ffffff"
    rounded: "{rounded.pill}"
    width: "220px"
    height: "44px"
    typography: "{typography.indicator}"
  meeting-badge:
    backgroundColor: "{colors.indicator-black}"
    textColor: "#ffffff"
    rounded: "{rounded.pill}"
    width: "210px"
    height: "30px"
    typography: "{typography.indicator}"
---

# Design System: Lokalschrift

## Overview

**Creative North Star: "Das stille Werkzeug"**

Lokalschrift is a quiet tool. It sits in the tray and does its work from a key while attention stays on another app, and when its window does open, the transcripts, summaries and tasks carry the page. The interface steps back, and a few status signals say what matters: recording, busy, ready.

The window is drawn with gpui, and its look is Lokalschrift's own: the tokens live in `src/ui/look.rs`, and every control on a page is drawn there or in `src/ui/fields.rs`, rather than taken from a component library. The values started as the defaults of egui, the toolkit the window was first built with, and are kept on purpose, so the window looked the same after the switch. It follows the Windows light or dark setting. Lokalschrift's own marks are the three status colors, the speaker colors in both themes, the outlines on controls, the spacing, the tray icon and the two small floating indicators.

It's compact in the small and airy in the large: controls stay small and quick, while pages have a wide margin and groups stand well apart.

**Key Characteristics:**
- Follows the Windows light or dark setting, with colors chosen to read in both
- Small, equal controls, with no primary button
- Flat pages, with shadows only on dialogs and menus
- Color only for status and for telling speakers apart
- One light font, with emphasis by brightness
- All text in German, addressing the user as du

## Colors

A neutral gray surface in light and dark, with color kept for status and for telling speakers apart. Every color comes in a `-dark` and a `-light` value, chosen in `Tokens::new` from the theme Windows asks for.

### Primary

Lokalschrift has no primary brand color. The status colors below do that work, and only when something is happening.

- **Aufnahmerot** (`recording-red`): the tray icon and the indicators' dot while recording. It means the microphone is open.
- **Bernstein** (`busy-amber`): the tray icon and indicator while Lokalschrift is working or loading, the yellow a user sees while the speech model loads.
- **Bereit-Grün** (`ready-green`): the tray icon when Lokalschrift is ready, and the app's window icon.

### Secondary

- **Link Blue** (`link-blue-dark`, `link-blue-light`): links, including a meeting's title heading its tasks, and the licence links in Über Lokalschrift.
- **Selection Blue** (`selection-dark`, `selection-light`) with **Selection Text** (`selection-text-dark`, `selection-text-light`): the chosen tab, the chosen entry in a list or drop-down, the chosen meeting and history entry, and the focus ring of a text field.

### Tertiary

The eight **Speaker Colors** (blue, green, orange, lilac, coral, teal, yellow and pink, each with a `-dark` and a `-light` value) mark who is speaking in a transcript, assigned in the order speakers appear and repeating after eight. They color the speaker's name only, never the text. The light values are the same hues made dark enough to read on the light panel.

### Neutral

- **Panel** (`panel-dark`, `panel-light`): window background, dialog and menu fill.
- **Field** (`field-dark`, `field-light`): the inside of text fields and checkboxes, the darkest or lightest surface on a page.
- **Control** (`button-dark`, `button-light`, with their hover and pressed steps): button and drop-down background.
- **Line** (`line-dark`, `line-light`): separators, and the edge of dialogs and menus.
- **Outline** (`outline-dark`, `outline-light`): the thin edge of buttons, fields, drop-downs and checkboxes, without which they barely show against the page.
- **Text** (`text-dark`, `text-light`): hints and explanations around the content, labels of checkboxes, unchosen tabs and the names of settings.
- **Control Text** (`button-text-dark`, `button-text-light`): button and field text, and also what a page is there to be read, such as transcripts, summaries and tasks. In code this is the reading color.
- **Strong** (`strong-dark`, `strong-light`): emphasis, which is brighter rather than bolder: a task's person, a dialog's title, a summary's bold text and headings, and any control under the pointer.
- **Quiet Gray** (`quiet-gray-dark`, `quiet-gray-light`): times and the playing hint in a transcript, "Nicht zugeordnet" where speech is nobody's, a task's deadline, and why nobody was suggested.
- **Hint** (`hint-dark`, `hint-light`): the hint inside an empty field.
- **Indicator Black** (`indicator-black`): the two floating indicators, the same in light and dark mode at 92% opacity, as they float over other apps.

### Named Rules

**The Status Only Rule.** Red, amber and green only ever say recording, busy and ready. Don't use them for decoration, or for errors in the window.

**The Name Not Text Rule.** A speaker's color is on the name. The transcript's text stays in the reading color, so it stays readable however many speakers there are.

**The Both Themes Rule.** Every text color reaches 4.5:1 on its background in both light and dark mode, and a control's outline reaches 3:1. A test checks this.

## Typography

**Body Font:** Ubuntu Light, built into the program from `assets/fonts`, with Windows' own fonts as fallback for characters it lacks
**Indicator Font:** Segoe UI, for the floating indicators, drawn directly by Windows

**Character:** A single plain, light sans at one small size. Hierarchy comes from brightness rather than from size or weight.

### Hierarchy

- **Section heading** (16px, Strong): a heading inside a summary, and the two headings on the Sicherung page. It's the largest text in the window.
- **Body** (13px): transcripts, summaries, tasks, settings and hints. It wraps to the width it's given.
- **Label** (13px): buttons, tabs, fields, drop-downs and checkboxes, the same size as body, on one line.
- **Indicator** (14px, regular weight, white): text on the floating indicators.

### Named Rules

**The Strong Is Bright Rule.** Emphasis means a brighter text color, as there's only one font weight. A speaker's name, a task's person, and a summary's bold text all work this way, so don't expect bold to stand out on its own.

## Layout

The window opens at 900 by 600, centered on its screen, and is freely resizable down to 480 by 320, with no breakpoints. Tabs for Verlauf, Meetings, Aufgaben, Wörterbuch and Einstellungen run along the top, 4px apart, and each fills the page below them.

The Meetings tab has two panes: a list of fixed width (280px) and the chosen meeting beside it, with its actions in rows at the bottom, which wrap if a label is long. Einstellungen has the same two panes: a short list of sections (150px) and one section beside it, as a grid of a row name (a 130px column, level with the top of its row) and its controls, 24px apart. Lists scroll inside their page, with a scrollbar, while actions stay in view.

The rhythm has three steps: lines in a group stay close (6px), groups stand well apart (20px), and the page keeps a wide margin (16px). Controls in a row are 8px apart. Space separates groups, such as a meeting's tasks from the next meeting's. Lines are kept for the big divisions, under the tabs and between the two panes. A heading has more room above it than below.

A task row wraps instead of running off the window, and a test checks that controls stay inside the page's margin at the window's opening size. German labels are long, so check new ones against that.

## Elevation & Depth

Pages are flat. Depth appears only where something takes precedence over the page, which means dialogs and menus. Everything else is separated by thin lines and by space.

### Shadow Vocabulary

- **Dialog** (`0 10px 15px -3px rgba(0, 0, 0, 0.1), 0 4px 6px -4px rgba(0, 0, 0, 0.1)`, gpui's `shadow_lg`): dialogs, such as confirmations before sending or deleting.
- **Menu** (`0 4px 6px -1px rgba(0, 0, 0, 0.1), 0 2px 4px -2px rgba(0, 0, 0, 0.1)`, gpui's `shadow_md`): drop-down lists and the right-click menu.

### Named Rules

**The Flat Page Rule.** A page has no raised surfaces, so no cards. A raised surface always means "deal with this first". An outline on a control only marks its edge, and doesn't raise it.

## Shapes

Gently curved corners throughout: 6px on buttons, fields, tabs, drop-downs, dialogs and menus, and a tighter 3px on the small checkbox. Separators are straight 1px lines. The one strong silhouette is the floating indicators, full pills so that they read as something other than the app's window, with rounded level bars inside the larger one.

The few icons are Lucide's, drawn as lines in the text color: a tick in a checkbox, a chevron on a drop-down and on a fold, and a turning circle while something is worked on (`assets/icons`).

## Components

### Buttons

Compact and quick, all of equal rank.

- **Shape:** gently curved (6px), 20px high with the label centered, 8px at the sides, and a thin Outline. A label never wraps.
- **Default:** the Control background with Control Text. There's no primary or colored variant, so what a button does is said in its label.
- **Hover / Pressed:** a step lighter fill on hover in dark mode (darker in light mode) with Strong text, and pressing steps the fill once more, without animation.
- **Disabled:** at half opacity, and clicking does nothing, for instance "Hinzufügen" while there's nothing to add.
- **Small buttons:** "Bearbeiten" and "Löschen" in a task row, with 4px at the sides, so a row stays one line.

### Navigation

- **Tabs:** selectable labels in a row at the top, in Text color without any background until the pointer is over them. The chosen one has the Selection fill and Selection Text, and the same treatment marks chosen entries in lists, in a drop-down's choices and in Settings' list of sections.
- **Links:** Link Blue, underlined while the pointer is over them.
- **Folds:** the history's headings, a chevron and the heading in Strong. A day's heading starts open, older weeks and months start folded, and a search opens them all.

### Inputs / Fields

- **Style:** the Field background with a thin Outline, 20px high, one line, with a Hint inside saying what it's for, as there are no separate field labels. Passphrases and keys show as dots.
- **Focus:** a Selection-colored ring.
- **No menu:** a right click on a field shows nothing, as gpui-component's menu would be in English. The keys do the same work.
- **Search fields:** span the full width above their list, except on Aufgaben, where the search shares a row with its filters and the copy button.

### Checkboxes

- **Style:** a 14px box on the Field background with a thin Outline and 3px corners, and a Strong tick when checked. The label follows 6px after it, in Text color, and turns Strong under the pointer. Clicking the label toggles it too.

### Drop-downs

- **Style:** a button with the chosen value and a small chevron, as wide as its label. It opens a menu below it: Panel fill, a Line edge, the Menu shadow and 4px inside, its choices marked like tabs. A click anywhere else closes it and does nothing else.

### Hover Hints

- **Style:** gpui-component's tooltip, in Panel and Text colors. What a setting does beyond its one line, and what a click or right click on a transcript part does, as nothing else marks it.

### Settings

- **Sections:** Diktat, Meetings, Sprecher, Zusammenfassungen, Modelle, Allgemein, Sicherung and Über Lokalschrift, one at a time, each fitting the window without scrolling unless it has a long list.
- **Rows:** a control with at most one short line below it. What can wait goes into a hover hint on the control, and what the user has to agree to goes into a dialog.

### Dialogs

- **Style:** 460px wide, Panel fill, a Line edge, the Dialog shadow and 8px inside, centered and neither movable nor resizable. The title is in Strong above a line, and "Ja" and "Nein" come at the end. The page behind takes no clicks until the dialog is answered, and isn't dimmed.
- **When:** before anything that sends data, downloads gigabytes, deletes, or stores voice prints. The text says plainly what will happen. A problem to report uses the same dialog with "OK".

### Transcript Parts

- **Style:** the speaker's name in their Speaker Color and a time in Quiet Gray, then the text below it in the reading color, 2px apart, with 12px before the next part. A hover hint names the click and right-click actions, as nothing else marks them.
- **Active:** "Wird abgespielt" in Quiet Gray next to the time.
- **Right click:** a small menu at the pointer with "Wort korrigieren…", styled like a drop-down's.
- **Unassigned:** speech Lokalschrift can't tell to be anyone's, such as a lone "Ja.", is labelled "Nicht zugeordnet" in Quiet Gray and not bright. It is nobody, so it takes no Speaker Color, leaves the colors of the people after it as they were, and isn't offered for naming.

### Voice Notes

- **Style:** one or two plain lines above a meeting's tabs. What just happened to a voice is in normal text. Why nobody was suggested is in Quiet Gray, as it's only there for anyone wondering.
- **Suggestions:** a sentence in the reading color with "Ja" and "Nein" on the same row, never applied without a click.
- **Wording:** says what happened and what can be done, and never blames the user. Someone heard only in short interjections is told apart from someone who spoke too briefly: "nur kurze Einwürfe" rather than a number of seconds.

### Task Rows

- **Style:** a checkbox, the person in Strong, the task in the reading color, the deadline in Quiet Gray, and two small buttons, wrapping as needed, under a meeting's title as a link. Done tasks are struck through.

### Floating Indicators

Lokalschrift's signature. Small dark pills that float above every other app and let clicks pass through, as attention is elsewhere. They're drawn by the shell with Windows itself, not by gpui.

- **Recording indicator** (220 by 44, bottom center, 32px above the taskbar): a status dot, then live level bars or a short message. It shows during dictation.
- **Meeting badge** (210 by 30, top center, 8px from the screen's edge): a red dot, "Meeting-Aufnahme", and the elapsed time. It stays up for as long as a meeting is recording.
- **Meeting question** (500 by 56, bottom center, 12px above where the recording indicator shows): a red dot, "Teams-Meeting erkannt" in semibold 15px, the hint to press Right Ctrl in lighter 13px below it, and a close cross at the right end. The one indicator that takes clicks, and only on the cross, without taking the keyboard from the meeting. It goes after two minutes unanswered.
- **Out of screen sharing:** all three stay out of shared screens and screenshots, as the main window does, unless that's turned off in Settings.

### Tray Icon

The status at a glance: Bereit-Grün when ready, Bernstein when busy, and Aufnahmerot when recording.

- **Glyph:** white on the status color, a microphone in its cradle whose stand runs on into a wave of writing, with two lines of text beside the head, from `assets/lokalschrift-glyph.svg`. The app draws it itself at every size, so it stays sharp.
- **Small sizes:** up to 24 pixels, as beside the clock, the simpler `assets/lokalschrift-glyph-small.svg`: a bigger microphone with thicker lines, its stand turning into one straight line of text. Lines are never thinner than 1.4 pixels.

## Do's and Don'ts

### Do:
- **Do** keep controls compact (20px high, 6px corners) and give the room to the space between groups and sections, using space before lines.
- **Do** say what a button does in its German label, addressing the user as du, as buttons don't carry rank by color.
- **Do** check new colors in both light and dark mode, as Lokalschrift follows the Windows setting.
- **Do** use the reading color for what a page is there to be read, and normal text only for what explains it.
- **Do** ask in a dialog before anything that sends data or can't be undone, and say so plainly.
- **Do** check long German labels against the window's opening width of 900.
- **Do** keep a setting to one short line of explanation, with the rest in a hover hint.
- **Do** build a new control from `look.rs` and `fields.rs`, so it registers its label for the tests and keeps the window's look.

### Don't:
- **Don't** use the status colors for anything but recording, busy and ready.
- **Don't** add a primary button color, or cards and shadows on a page.
- **Don't** color transcript text by speaker, only the name.
- **Don't** use a dark mode color on the light panel or the other way around: the dark speaker colors reach only 1.6:1 to 2.7:1 there.
- **Don't** use characters that Ubuntu Light lacks, such as arrows, as Windows draws them in another font that doesn't match. The pictures from `draw_the_pages` show it.
- **Don't** use a gpui-component control whose own words would show, such as its menus, as they're in English.
