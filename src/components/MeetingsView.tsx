export function MeetingsView() {
  return (
    <section className="panel">
      <div className="panel-header">
        <div>
          <h2>3-Hour Meetings</h2>
          <p className="muted">
            Local private transcription and speaker diarization for long Bengali + English
            recordings.
          </p>
        </div>
        <span className="status-pill upcoming">Phase 4</span>
      </div>

      <div className="dropzone-placeholder">
        <div className="dropzone-icon" aria-hidden="true">
          🎙️
        </div>
        <h3>Drag &amp; Drop .m4a / Audio Recordings</h3>
        <p className="muted">
          Coming in Phase 4: native <code>whisper-rs</code> (Vulkan GPU) transcription +{" "}
          <code>sherpa-onnx</code> speaker diarization (<code>SPEAKER_00</code>,{" "}
          <code>SPEAKER_01</code>…) with optional cloud mode and Markdown transcript polish.
        </p>
      </div>
    </section>
  );
}
