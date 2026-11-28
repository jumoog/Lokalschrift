# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

Lokalschrift is really a native Windows desktop app, built with Rust and gpui. The record only knows `web`, `ios`, `android` and `adaptive`, so `web` stands in for "not a mobile platform". There is no browser, no responsive layout and no web deployment.

## Users

Kilian and colleagues: a small circle of people who know each other, speak German, and work on Windows. Colleagues should be able to use Lokalschrift without being shown how.

They use it in two situations:

- **Dictating:** typing into any app, hands on the keyboard, with attention on that other app and not on Lokalschrift.
- **After a meeting:** usually a Teams call, going through who said what, the summary, and the tasks that came out of it.

## Product Purpose

Lokalschrift turns German speech into text on the user's own computer. It pastes dictation into whichever app has focus, and turns meetings into transcripts that show who said what, with an optional summary and a list of tasks.

It succeeds when people can dictate and keep a record of their meetings without handing their speech or their colleagues' speech to anyone.

## Positioning

Everything stays local. Speech, transcripts, summaries, tasks and voice prints stay encrypted on the user's computer, and the speech models run there, on the NPU where there is one. Anything that would send data elsewhere is off until the user chooses it, and is named at the moment it happens.

## Operating Context

- Lives in the Windows system tray, and works without its window being open. Dictation runs from a key, by default Right Ctrl.
- Opening the window asks Windows to confirm who's there, by Windows Hello or password, and closing it locks it again.
- Used alongside Microsoft Teams, whose meetings Lokalschrift can notice, and offer to record once everyone has agreed.
- The window is shown while screens may be shared, so it stays out of screen sharing and screenshots unless turned off.
- Installed from a GitHub release with an installer, with models downloaded on first use. After that it works offline.

## Capabilities and Constraints

- **Dictation:** hold to talk or hands-free, Escape to discard, a choice of what stays on the clipboard, a dictionary, and optional rewriting by a local model.
- **Meetings:** recording or importing, telling speakers apart, renaming them, summaries, playing a part of the transcript, correcting a word, search and export.
- **Tasks:** a list collected from summaries, grouped by meeting, which can be ticked, changed, added to, filtered and copied.
- **Voices:** recognizing named speakers in later meetings, off by default and confirmed with one click.
- **Summaries:** a local model by default. A local model server or Claude can be chosen instead. Choosing Claude sends transcripts to Anthropic, so it asks first.
- **Language of the app:** German throughout, addressing the user as "du". The README is German too. Code comments stay English.
- **Speech:** tuned for German. Other languages aren't a goal.
- **Data:** nothing is stored in plaintext. Losing the key loses the data, and there is no recovery.
- **Limits to keep stating:** models can miss a task, give it to the wrong person, or suggest the wrong voice. Lokalschrift says so rather than implying certainty.

## Brand Commitments

- The name is `Lokalschrift`, with a capital L. It says what the app is for: writing, done locally.
- Lokalschrift is an independent implementation. It doesn't take code, wording or design from other apps.
- The icon is `assets/lokalschrift.ico`.

## Evidence on Hand

- `README.md` describes all features, their limits, and how encryption works.
- Measured once on a recorded call: the same person's voice in two halves of it was 0.95 to 0.97 alike, another person's 0.45 to 0.48. This hasn't been tried across different days or microphones.
- There are no testimonials, customers, benchmarks or press. Don't invent any.
- Real transcripts and summaries are private. Examples use made-up meetings.

## Product Principles

- **Local by default.** Nothing leaves the computer unless the user chose that, and knows it at the moment it happens.
- **Ask before anything sensitive.** Voice prints, recording others and sending transcripts each need a clear choice, and other people's consent is mentioned where it matters.
- **Honest about limits.** A wrong result from a model is expected, so it's always shown as something to check, and never applied to someone's name without a click.
- **The window always opens.** Whatever Lokalschrift is working on, such as a long meeting, opening the window never waits for it.
- **Stay out of the way.** Dictation works from a key in another app, and a failure in one feature doesn't take the others down.
- **Works without an explanation.** A colleague can find their way without being shown how, in German.
