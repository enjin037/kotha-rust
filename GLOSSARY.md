# Kotha (`কথা`)

A Windows desktop application for Bangladeshi Bengali and English code-switching voice dictation and multi-hour meeting transcription.

## Transcription

**Dictation**:
A short, live voice-typing capture triggered from any Windows application and pasted directly at the user's cursor.
_Avoid_: Recording, voice note

**Meeting Session**:
A long-form audio transcription job (up to three hours) that produces a timestamped, speaker-attributed Markdown transcript from a saved audio file.
_Avoid_: Batch job, dictation

**Mixed-Script Output**:
Transcription text that preserves Bangladeshi Bengali words in native `বাংলা` script alongside English technical or conversational words in Latin script.
_Avoid_: Banglish, transliteration

**Custom Vocabulary**:
A user-curated list of domain terms, proper nouns, and `বাংলা` or English words supplied to improve recognition accuracy.
_Avoid_: Dictionary, wordlist

**Local GPU Worker**:
An isolated background transcription process that runs offline inference on the user's GPU and terminates automatically after inactivity so the discrete GPU returns to 0 MB VRAM idle sleep.
_Avoid_: Engine, daemon

**Model Profile**:
A cataloged offline speech model together with its download source, intended language role (Bangla+English code-switching, Bangla-only, or English-only), and inference constraints (such as whether segment timestamps are supported).
_Avoid_: Checkpoint, weight file, model preset

**Local LLM Worker**:
An isolated, on-demand `llama-server` (Vulkan/CUDA) child process used for offline Speech-LLM transcription (**Gemma 4 E2B-it**), managed under the same inactivity unload timer as the **Local GPU Worker** so the discrete GPU returns to 0 MB VRAM idle sleep.
_Avoid_: LLM daemon, inference server

**Local CPU Worker**:
An isolated, CPU-only background transcription process (0 MB VRAM even while active) managed under the same inactivity unload timer as the **Local GPU Worker** so idle memory returns to baseline.
_Avoid_: CPU engine, in-process runner, CPU daemon

**Output Style**:
The selectable script formatting mode applied to **Dictation** transcripts: `mixed script` (`বাংলা` + English), `clean bangla` (pure `বাংলা`), or `romanized` (Latin-script phonetic Bengali).
_Avoid_: Transliteration mode, script preset, language style

**Cursor Mode**:
Context-aware **Dictation** adaptation that detects the active foreground Windows application and adjusts tone, brevity, and filler-word stripping (`um`, `uh`, `মানে`, `basically`) for chat, documents, or email.
_Avoid_: App profile, smart formatting, context prompt

**Battery Saver**:
Power-aware routing that detects when the laptop is running on battery and favors cloud or lighter **Model Profiles** to prevent discrete GPU thermal throttling.
_Avoid_: Eco mode, low-power mode, power profile

**Meeting Moments**:
Structured highlights extracted on demand from a speaker-labeled **Meeting Session** transcript, surfacing action items, decisions, and clickable timestamped jumps.
_Avoid_: Summary, meeting notes, AI recap

**Phonetic Keyboard**:
Kotha's system-wide Avro/Ridmik-style Bengali typing engine driven by a low-level Windows keyboard hook that converts typed Latin words into Unicode `বাংলা` at word boundaries across any application.
_Avoid_: IME, input method, transliterator, Avro clone

**Chunked Local Streaming**:
Pause-segmented local **Dictation** decoding that transcribes completed speech pauses on the warm local worker while the speaker continues talking, streaming live previews into the **Floating HUD Pill** and delivering the stitched transcript cleanly on stop.
_Avoid_: local live mode, VAD mode

**Live Local Streaming**:
Continuous sub-second local **Dictation** decoding with periodic full-context re-decoding on a warm local worker, streaming live previews into the **Floating HUD Pill** and delivering the final transcript on stop.
_Avoid_: local live mode, chunked streaming, real-time VAD

**Custom Model**:
A user-imported local model file or user-supplied HTTPS model URL registered alongside Kotha's built-in **Model Profiles** with an explicit language role and binary header validation.
_Avoid_: sideloaded model, external checkpoint

**Spell Corrector**:
A deterministic Latin-only post-transcription repair pass that fixes misspelled English words in code-switched **Dictation** while leaving all `বাংলা` Unicode text untouched by construction.
_Avoid_: autocorrect, grammar fixer

## Interface

**Editorial Canvas**:
The main window's full-viewport surface composed of horizontally gliding **Stages** where **Dictation**, **Meeting Session**, and preferences transition smoothly without a sidebar.
_Avoid_: Dashboard, settings page

**Stage**:
A single full-viewport chapter of the **Editorial Canvas** (Dictate, Meetings, or Settings) that glides horizontally into view while outgoing chapters fade out smoothly.
_Avoid_: Tab pane, page, route

**Floating Pill Dock**:
The centered, translucent top bar integrated into the frameless window header that glides smoothly between **Stages** on the **Editorial Canvas** and exposes quick theme and idle-VRAM status.
_Avoid_: Sidebar, navigation rail, toolbar

**Voice Orb**:
The living iridescent liquid-metal sphere that anchors Kotha's visual identity across both the **Editorial Canvas** and the **Floating HUD Pill**, reacting live to microphone energy and transcription state.
_Avoid_: Avatar, mascot, spinner

**Floating HUD Pill**:
The compact, non-focusable, click-through overlay anchored at the bottom-center of the primary monitor during active **Dictation**, displaying the **Voice Orb**, live audio bars, and streaming words without stealing focus from the target application.
_Avoid_: Toast, popup, modal
