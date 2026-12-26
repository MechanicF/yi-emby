# Third-party components

- Anime4K shaders v4.0.1 by bloc97 — MIT License (https://github.com/bloc97/Anime4K), bundled in src-tauri/resources/shaders/.
- mpv v0.42.0-269-gafd386480 (shinchiro/mpv-winbuild-cmake release 20261210, built 2026-12-10; libplacebo v7.414.0, FFmpeg N-129782-ga08586ab6) — mpv is GPL/LGPL. Since 0.7.0 the texture engine loads libmpv-2.dll in-process via electron-libmpv; the compatibility engine runs the bundled mpv.exe as a separate process. Both come from the same pinned build (electron/scripts/ci-build-windows.ps1); update this line whenever the pin changes. Source: https://github.com/mpv-player/mpv
- Electron — MIT License (https://www.electronjs.org). electron-updater / electron-log — MIT.
- Vue 3 — MIT License (https://vuejs.org).
- TanStack Virtual (@tanstack/vue-virtual) — MIT License (https://tanstack.com/virtual), media-library grid virtualization.
- AutoAnimate (@formkit/auto-animate) — MIT License (https://auto-animate.formkit.com), list animations.
- VueUse (@vueuse/core) — MIT License (https://vueuse.org).
- zod — MIT License (https://zod.dev), IPC message validation.
- Noto Sans SC (思源黑体) variable font, subset woff2 (wght 400-700, GB2312 + Big5 common + kana) — SIL Open Font License 1.1. Source: https://github.com/google/fonts/tree/main/ofl/notosanssc (subset generated locally with fontTools; license at frontend/src/assets/fonts/OFL.txt).
- Noto Serif SC (思源宋体) 600, subset woff2 (same charset) — SIL Open Font License 1.1. Source: https://github.com/google/fonts/tree/main/ofl/notoserifsc (subset generated locally with fontTools; same OFL.txt).
- shadcn-vue component patterns (https://www.shadcn-vue.com) — MIT; component source copied into frontend/src/components/ui/ and adapted to this app's design tokens (owned code, no runtime dependency on shadcn-vue itself).
- Reka UI — MIT (https://github.com/unovue/reka-ui), headless primitives under the ui components.
- Tailwind CSS v4 — MIT (https://tailwindcss.com), utilities only (no preflight; theme tokens alias the app's CSS variables).
- class-variance-authority / clsx / tailwind-merge — MIT, variant + class merging helpers.
- vue-sonner — MIT (https://github.com/xiaoluoboding/vue-sonner), toast (shadcn-vue Sonner).
- cmdk-vue — MIT (https://github.com/unovue/cmdk-vue), command palette filtering.
- Lucide icons (@lucide/vue) — ISC (https://lucide.dev).

Danmaku matching/scoring logic was rewritten in Rust inspired by the algorithm
flow of dd-danmaku and uosc_danmaku (both MIT); no code was copied and no
uosc UI is bundled.
- Pinia (https://pinia.vuejs.org) — MIT License, Vue central state store (0.6.15).
- electron-libmpv (https://github.com/REVENGE977/electron-libmpv) — MIT License, libmpv render API shared-texture embedding (0.7.0).
