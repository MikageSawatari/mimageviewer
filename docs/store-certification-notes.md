# Microsoft Store の「認定の注意事項」

Partner Center の「プロパティ」→「認定の注意事項」(2,000 字まで) に貼る文。2026-12-31 に利用者が了承した。

- 版番号や日付は書かない。次の版でも、原則そのまま使う。
- 通信・権限・起動時の動きに関わる機能を足した時だけ、`htdocs/mimageviewer/privacy.html` と照らして見直す。
- 改行を CRLF で数えて 2,000 字以内にする (2026-12-31 の版は 1,972 字)。

```text
mImageViewer is a Japanese local image, comic, video and music viewer for Windows 11 (x64). No account is needed and no personal data is collected.

Installer: setup.exe needs administrator elevation (UAC) and installs silently with /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP-. On first launch the app extracts bundled components into %APPDATA%\mimageviewer. A "起動中…" (Starting…) spinner shows for a few seconds, then a first-run dialog; press "開始" (Start) to reach the main view.

To test: install, launch, press "開始", and open a folder with images. With the default settings, the only network access the app makes on its own is an update check on our GitHub release page.

Main optional features, used only after the user turns them on or confirms:
- Add-on AI models (captions, transcription, tagging, upscaling and others): downloaded from our GitHub Releases. Processing is on the PC. Some need a supported GPU.
- AI integration (MCP): an AI app on the same PC can search and organize the library through a local connection. The AI app may send what it receives to its own provider.
- Remote viewing: the user's own phone or tablet can browse the library with a PIN. The server listens only inside the PC; outside access needs Tailscale, set up by the user.
- Start with Windows: starts in the notification area after sign-in.
- Audio adjustment (WebView2): the Headphone EQ search downloads measurement data from the AutoEQ project on GitHub.
- Browser integration: with our extension, an image the user picks in the browser is saved locally and opened in the app.

If the display cannot start, a message shows the GPU, driver and log folder.

If it fails or hangs at launch, please share:
(1) the folder %LOCALAPPDATA%\mimageviewer\startup-logs,
(2) the folder %APPDATA%\mimageviewer\logs,
(3) the output of "dxdiag /t dxdiag.txt",
(4) the device model, how long you waited and, if possible, a memory dump of mimageviewer-core.exe.
Thank you.
```
