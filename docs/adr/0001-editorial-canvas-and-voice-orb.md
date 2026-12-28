# Continuous Editorial Canvas & 0 MB VRAM Voice Orb

We replaced Kotha's v0.2.0 Windows 11 Mica + `NavigationView` sidebar shell with a frameless continuous editorial canvas (`adamperlis.com`-inspired warm light/dark surfaces, floating top pill dock, inline tactile chips) anchored by a pure CSS/SVG liquid-metal **Voice Orb**. Windows Mica with stacked `SettingsCard` rows felt visually dull and overly rigid for a personal voice instrument, and a WebGL shader sphere would wake the discrete GPU on Optimus laptops—violating Kotha's 0 MB idle VRAM guarantee.

## Considered Options

- **Windows 11 Fluent 2 + Mica `NavigationView` (v0.2.0):** Built and tested, then dropped because translucent gray Mica over dark/light wallpapers muted contrast and the sidebar + boxed cards broke flow between Dictation, Meetings, and Settings.
- **WebGL / Three.js 3D Chrome Sphere:** Rejected because initializing a persistent WebGL context in WebView2 allocates dGPU VRAM and prevents Optimus laptops from entering D3cold sleep while Kotha sits in the tray.

## Consequences

- Main window uses `decorations: false` with a custom drag region integrated into the Floating Pill Dock and explicit minimize/maximize/hide-to-tray controls; Mica `windowEffects` are removed from `tauri.conf.json`.
- All iridescent chrome, chromatic shimmer, and live 20 Hz RMS motion on the Voice Orb must remain pure CSS/SVG (no WebGL/WebGPU contexts).
