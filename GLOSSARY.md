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

## Interface

**Editorial Canvas**:
The main window's scrollable surface composed of full-viewport **Stages** where **Dictation**, **Meeting Session**, and preferences glide smoothly into one another without hard tab cuts or a sidebar.
_Avoid_: Dashboard, settings page

**Stage**:
A single full-viewport chapter of the **Editorial Canvas** (Dictate, Meetings, or Settings) that locks cleanly into view and dissolves smoothly into nothing as the user glides to another chapter.
_Avoid_: Tab pane, page, route

**Floating Pill Dock**:
The centered, translucent top bar integrated into the frameless window header that jumps smoothly between sections of the **Editorial Canvas** and exposes quick theme and idle-VRAM status.
_Avoid_: Sidebar, navigation rail, toolbar

**Voice Orb**:
The living iridescent liquid-metal sphere that anchors Kotha's visual identity across both the **Editorial Canvas** and the **Floating HUD Pill**, reacting live to microphone energy and transcription state.
_Avoid_: Avatar, mascot, spinner

**Floating HUD Pill**:
The compact, non-focusable, click-through overlay anchored at the bottom-center of the primary monitor during active **Dictation**, displaying the **Voice Orb**, live audio bars, and streaming words without stealing focus from the target application.
_Avoid_: Toast, popup, modal
