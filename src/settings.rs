//! What the user chose in Settings, as it's kept in the database: each setting's key, what it means
//! when it was never set, and what it means when it can't be read.

use crate::hotkey::{DEFAULT_HOTKEY, TalkMode};
use crate::insert::AfterPaste;
use crate::llm_server::ServerSettings;
use crate::models::{SpeakerModel, SpeechModel, speaker_model, speech_model};
use crate::store::Store;
use anyhow::Result;

const HOTKEY_SETTING: &str = "hotkey";
const KEEP_AUDIO_SETTING: &str = "keep_meeting_audio";
const OFFER_RECORDING_SETTING: &str = "offer_teams_recording";
const FOLLOW_TEAMS_MUTE_SETTING: &str = "follow_teams_mute";
const SPEAKER_MODEL_SETTING: &str = "speaker_model";
const SPEECH_MODEL_SETTING: &str = "speech_model";
const SUMMARY_ENGINE_SETTING: &str = "summary_engine";
const POLISH_SETTING: &str = "polish_dictation";
const PROTECT_SETTING: &str = "protect_window";
const TALK_MODE_SETTING: &str = "talk_mode";
const RECOGNIZE_SETTING: &str = "recognize_voices";
const PHRASES_FIRST_SETTING: &str = "whisper_phrases_first";
const AFTER_PASTE_SETTING: &str = "after_paste";
const SERVER_URL_SETTING: &str = "summary_server_url";
const SERVER_MODEL_SETTING: &str = "summary_server_model";
const SERVER_KEY_SETTING: &str = "summary_server_key";
/// Where LiteLLM's proxy listens unless told otherwise. LightLLM's differs, and can be typed in.
const DEFAULT_SERVER_URL: &str = "http://localhost:4000";

/// What writes summaries. Only `Here` is used until the user chooses otherwise.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum SummaryEngine {
    Here,
    /// Through Claude Code, which sends the transcript to Anthropic.
    Claude,
    /// A language model server on this computer.
    Server,
}

/// If the setting can't be read or is one this version doesn't know, nothing leaves Lokalschrift.
pub fn summary_engine(store: &Store) -> SummaryEngine {
    match store.setting(SUMMARY_ENGINE_SETTING, "").as_deref() {
        Ok("claude") => SummaryEngine::Claude,
        Ok("server") => SummaryEngine::Server,
        _ => SummaryEngine::Here,
    }
}

pub fn set_summary_engine(store: &Store, engine: SummaryEngine) -> Result<()> {
    let value = match engine {
        SummaryEngine::Here => "local",
        SummaryEngine::Claude => "claude",
        SummaryEngine::Server => "server",
    };
    store.set_setting(SUMMARY_ENGINE_SETTING, value)
}

pub fn server_settings(store: &Store) -> ServerSettings {
    ServerSettings {
        url: store
            .setting(SERVER_URL_SETTING, DEFAULT_SERVER_URL)
            .unwrap_or_else(|_| DEFAULT_SERVER_URL.to_string()),
        model: store.setting(SERVER_MODEL_SETTING, "").unwrap_or_default(),
        key: store.setting(SERVER_KEY_SETTING, "").unwrap_or_default(),
    }
}

pub fn set_server_settings(store: &Store, settings: &ServerSettings) -> Result<()> {
    store.set_setting(SERVER_URL_SETTING, settings.url.trim())?;
    store.set_setting(SERVER_MODEL_SETTING, settings.model.trim())?;
    store.set_setting(SERVER_KEY_SETTING, settings.key.trim())
}

/// Whether Lokalschrift makes voice prints to recognize people. Off until chosen, as it's biometric data about
/// everyone in a meeting. If the setting can't be read, the answer is no.
pub fn recognizes_voices(store: &Store) -> bool {
    store
        .setting(RECOGNIZE_SETTING, "0")
        .is_ok_and(|value| value == "1")
}

/// Turning this off also drops the prints of everyone in past meetings, which only exist to be
/// remembered later. People already remembered stay until they're deleted.
pub fn set_recognizes_voices(store: &Store, on: bool) -> Result<()> {
    // Prints first, so that failing leaves this on and saying so, not off with the prints still there.
    if !on {
        store.delete_meeting_voices()?;
    }
    store.set_setting(RECOGNIZE_SETTING, if on { "1" } else { "0" })
}

/// How the talk key is used. Holding it unless toggling was chosen.
pub fn talk_mode(store: &Store) -> TalkMode {
    match store.setting(TALK_MODE_SETTING, "").as_deref() {
        Ok("toggle") => TalkMode::Toggle,
        _ => TalkMode::Hold,
    }
}

pub fn set_talk_mode(store: &Store, mode: TalkMode) -> Result<()> {
    let value = match mode {
        TalkMode::Hold => "hold",
        TalkMode::Toggle => "toggle",
    };
    store.set_setting(TALK_MODE_SETTING, value)
}

/// What the clipboard holds after a paste. What it held before, unless chosen otherwise, since dictated
/// text left there could be read by other programs.
pub fn after_paste(store: &Store) -> AfterPaste {
    match store.setting(AFTER_PASTE_SETTING, "").as_deref() {
        Ok("dictated") => AfterPaste::Dictated,
        Ok("nothing") => AfterPaste::Nothing,
        _ => AfterPaste::Previous,
    }
}

pub fn set_after_paste(store: &Store, after: AfterPaste) -> Result<()> {
    let value = match after {
        AfterPaste::Previous => "previous",
        AfterPaste::Dictated => "dictated",
        AfterPaste::Nothing => "nothing",
    };
    store.set_setting(AFTER_PASTE_SETTING, value)
}

/// Whether the window stays out of screen sharing and screenshots. On until turned off, and also if the
/// setting can't be read, as a window shared by accident can't be taken back.
pub fn protects_window(store: &Store) -> bool {
    !store
        .setting(PROTECT_SETTING, "1")
        .is_ok_and(|value| value == "0")
}

pub fn set_protects_window(store: &Store, protect: bool) -> Result<()> {
    store.set_setting(PROTECT_SETTING, if protect { "1" } else { "0" })
}

/// Whether dictation is rewritten to read smoothly. Off until chosen, as it adds a wait and needs the
/// language model in memory. If the setting can't be read, the answer is no.
pub fn polishes_dictation(store: &Store) -> bool {
    store
        .setting(POLISH_SETTING, "0")
        .is_ok_and(|value| value == "1")
}

pub fn set_polishes_dictation(store: &Store, polish: bool) -> Result<()> {
    store.set_setting(POLISH_SETTING, if polish { "1" } else { "0" })
}

/// Which model tells voices apart for meetings processed from now on.
pub fn chosen_speaker_model(store: &Store) -> &'static SpeakerModel {
    speaker_model(&store.setting(SPEAKER_MODEL_SETTING, "").unwrap_or_default())
}

pub fn choose_speaker_model(store: &Store, key: &str) -> Result<()> {
    store.set_setting(SPEAKER_MODEL_SETTING, key)
}

/// Which model turns speech into text. Parakeet unless Whisper was chosen.
pub fn chosen_speech_model(store: &Store) -> &'static SpeechModel {
    speech_model(&store.setting(SPEECH_MODEL_SETTING, "").unwrap_or_default())
}

pub fn choose_speech_model(store: &Store, key: &str) -> Result<()> {
    store.set_setting(SPEECH_MODEL_SETTING, key)
}

/// Whether Lokalschrift offers to record when a Teams meeting starts. It does unless turned off.
pub fn offers_recording(store: &Store) -> bool {
    store
        .setting(OFFER_RECORDING_SETTING, "1")
        .is_ok_and(|value| value == "1")
}

pub fn set_offers_recording(store: &Store, offers: bool) -> Result<()> {
    store.set_setting(OFFER_RECORDING_SETTING, if offers { "1" } else { "0" })
}

/// Whether a meeting recording leaves the microphone out while you're muted in Teams. It does
/// unless turned off.
pub fn follows_teams_mute(store: &Store) -> bool {
    store
        .setting(FOLLOW_TEAMS_MUTE_SETTING, "1")
        .is_ok_and(|value| value == "1")
}

pub fn set_follows_teams_mute(store: &Store, follows: bool) -> Result<()> {
    store.set_setting(FOLLOW_TEAMS_MUTE_SETTING, if follows { "1" } else { "0" })
}

/// Whether a meeting is written in whole stretches of speech and then given to speakers, rather than
/// one speaker turn at a time. A test, off until chosen, and only with Whisper, which gives the times
/// this needs. If the setting can't be read, the answer is no, which is the way that has been
/// measured.
pub fn writes_phrases_first(store: &Store) -> bool {
    store
        .setting(PHRASES_FIRST_SETTING, "0")
        .is_ok_and(|value| value == "1")
}

pub fn set_writes_phrases_first(store: &Store, on: bool) -> Result<()> {
    store.set_setting(PHRASES_FIRST_SETTING, if on { "1" } else { "0" })
}

/// Whether the next meeting is written first and then given to speakers: chosen, and Whisper is the
/// speech model.
pub fn meetings_written_first(store: &Store) -> bool {
    writes_phrases_first(store) && chosen_speech_model(store).key == "whisper"
}

/// The talk key's name. An error if the setting can't be read, as the app can't start without a key.
pub fn hotkey(store: &Store) -> Result<String> {
    store.setting(HOTKEY_SETTING, DEFAULT_HOTKEY)
}

pub fn set_hotkey(store: &Store, name: &str) -> Result<()> {
    store.set_setting(HOTKEY_SETTING, name)
}

/// Whether a meeting's audio is kept after its transcript is saved. Not unless chosen.
pub fn keeps_meeting_audio(store: &Store) -> Result<bool> {
    Ok(store.setting(KEEP_AUDIO_SETTING, "0")? == "1")
}

pub fn set_keeps_meeting_audio(store: &Store, keep: bool) -> Result<()> {
    store.set_setting(KEEP_AUDIO_SETTING, if keep { "1" } else { "0" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meetings::VoicePrint;
    use crate::secure::DATABASE_FILE;
    use crate::test_support::temp_dir;

    #[test]
    fn summaries_stay_here_until_something_else_is_chosen() {
        let dir = temp_dir();
        let store = Store::open(&dir.join(DATABASE_FILE), &[1; 32]).unwrap();
        assert_eq!(summary_engine(&store), SummaryEngine::Here);
        for engine in [
            SummaryEngine::Claude,
            SummaryEngine::Server,
            SummaryEngine::Here,
        ] {
            set_summary_engine(&store, engine).unwrap();
            assert_eq!(summary_engine(&store), engine);
        }
        store
            .set_setting("summary_engine", "from a later version")
            .unwrap();
        assert_eq!(summary_engine(&store), SummaryEngine::Here);
    }

    #[test]
    fn server_settings_are_kept_and_trimmed() {
        let dir = temp_dir();
        let store = Store::open(&dir.join(DATABASE_FILE), &[1; 32]).unwrap();
        assert_eq!(server_settings(&store).url, DEFAULT_SERVER_URL);
        assert_eq!(server_settings(&store).model, "");
        set_server_settings(
            &store,
            &ServerSettings {
                url: " http://localhost:8000 ".to_string(),
                model: " modell ".to_string(),
                key: " schluessel ".to_string(),
            },
        )
        .unwrap();
        let saved = server_settings(&store);
        assert_eq!(saved.url, "http://localhost:8000");
        assert_eq!(saved.model, "modell");
        assert_eq!(saved.key, "schluessel");
    }

    #[test]
    fn voices_are_only_recognized_once_chosen_and_turning_it_off_drops_past_prints() {
        let dir = temp_dir();
        let mut store = Store::open(&dir.join(DATABASE_FILE), &[1; 32]).unwrap();
        assert!(!recognizes_voices(&store));
        set_recognizes_voices(&store, true).unwrap();
        assert!(recognizes_voices(&store));

        let id = store.create_meeting("a", "queued", None, None).unwrap();
        let voice = VoicePrint {
            speaker: "1".to_string(),
            seconds: 60.0,
            print: vec![1.0, 0.0],
        };
        store.set_meeting_voices(id, "m", &[voice]).unwrap();
        store.remember_voice(id, "1", "Anna").unwrap();
        set_recognizes_voices(&store, false).unwrap();
        assert!(!recognizes_voices(&store));
        // Not remembered any more from this meeting, but what was chosen stays until it's deleted.
        store.remember_voice(id, "1", "Berta").unwrap();
        let known = store.known_voices().unwrap();
        assert_eq!(known.len(), 1);
        assert_eq!(known[0].name, "Anna");
    }

    #[test]
    fn the_talk_key_is_held_until_chosen_otherwise() {
        let dir = temp_dir();
        let store = Store::open(&dir.join(DATABASE_FILE), &[1; 32]).unwrap();
        assert_eq!(talk_mode(&store), TalkMode::Hold);
        set_talk_mode(&store, TalkMode::Toggle).unwrap();
        assert_eq!(talk_mode(&store), TalkMode::Toggle);
        set_talk_mode(&store, TalkMode::Hold).unwrap();
        assert_eq!(talk_mode(&store), TalkMode::Hold);
    }

    #[test]
    fn the_clipboard_gets_its_old_content_back_until_chosen_otherwise() {
        let dir = temp_dir();
        let store = Store::open(&dir.join(DATABASE_FILE), &[1; 32]).unwrap();
        assert_eq!(after_paste(&store), AfterPaste::Previous);
        for choice in [
            AfterPaste::Dictated,
            AfterPaste::Nothing,
            AfterPaste::Previous,
        ] {
            set_after_paste(&store, choice).unwrap();
            assert_eq!(after_paste(&store), choice);
        }
    }

    #[test]
    fn the_window_is_protected_until_turned_off() {
        let dir = temp_dir();
        let store = Store::open(&dir.join(DATABASE_FILE), &[1; 32]).unwrap();
        assert!(protects_window(&store));
        set_protects_window(&store, false).unwrap();
        assert!(!protects_window(&store));
        set_protects_window(&store, true).unwrap();
        assert!(protects_window(&store));
    }

    #[test]
    fn rewriting_dictation_is_off_until_chosen() {
        let dir = temp_dir();
        let store = Store::open(&dir.join(DATABASE_FILE), &[1; 32]).unwrap();
        assert!(!polishes_dictation(&store));
        set_polishes_dictation(&store, true).unwrap();
        assert!(polishes_dictation(&store));
    }

    #[test]
    fn the_speaker_model_is_the_default_until_changed() {
        let dir = temp_dir();
        let store = Store::open(&dir.join(DATABASE_FILE), &[1; 32]).unwrap();
        assert_eq!(chosen_speaker_model(&store).key, "eres2net");
        choose_speaker_model(&store, "titanet").unwrap();
        assert_eq!(chosen_speaker_model(&store).key, "titanet");
    }

    #[test]
    fn the_offer_is_on_until_turned_off() {
        let dir = temp_dir();
        let store = Store::open(&dir.join(DATABASE_FILE), &[1; 32]).unwrap();
        assert!(offers_recording(&store));
        set_offers_recording(&store, false).unwrap();
        assert!(!offers_recording(&store));
        assert!(follows_teams_mute(&store));
        set_follows_teams_mute(&store, false).unwrap();
        assert!(!follows_teams_mute(&store));
    }

    #[test]
    fn meetings_are_written_first_only_when_chosen_and_with_whisper() {
        let dir = temp_dir();
        let store = Store::open(&dir.join(DATABASE_FILE), &[1; 32]).unwrap();
        assert!(!writes_phrases_first(&store));
        set_writes_phrases_first(&store, true).unwrap();
        assert!(writes_phrases_first(&store));
        // Only Whisper gives the times it needs.
        assert!(!meetings_written_first(&store));
        choose_speech_model(&store, "whisper").unwrap();
        assert!(meetings_written_first(&store));
    }

    #[test]
    fn the_talk_key_and_kept_audio_have_their_defaults_until_changed() {
        let dir = temp_dir();
        let store = Store::open(&dir.join(DATABASE_FILE), &[1; 32]).unwrap();
        assert_eq!(hotkey(&store).unwrap(), DEFAULT_HOTKEY);
        set_hotkey(&store, "Pause").unwrap();
        assert_eq!(hotkey(&store).unwrap(), "Pause");
        assert!(!keeps_meeting_audio(&store).unwrap());
        set_keeps_meeting_audio(&store, true).unwrap();
        assert!(keeps_meeting_audio(&store).unwrap());
    }
}
