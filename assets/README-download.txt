mCut {VERSION}
====================

A light, fast video editor for Windows.


Getting started
---------------
1. Unzip this folder anywhere (Desktop, Documents, a USB stick...).
2. Double-click mcut.exe. Nothing to install.
3. Make a new project (or skip the start window), then drag videos, music and pictures
   onto the window or straight onto the timeline.
4. File > Export makes an MP4 (H.264 video, AAC sound).

Help > Keyboard Shortcuts lists every shortcut, and you can change them there.
Edit > Preferences (Ctrl+,) has the settings: auto-save, default lengths, playback...


Updates
-------
When mCut starts it asks GitHub whether there's a newer version. If there is, a button at
the top right downloads and installs it. Edit > Preferences turns that off, and Help >
Check for Updates looks right away. Nothing about you or your projects is sent.


What you need
-------------
- Windows 10 or 11, 64-bit.
- A graphics card with DirectX 11 (almost every PC from the last ten years). Without one,
  mCut still works, more slowly and without the shader effects.
- Windows' media features. They're built in, except on the "N" and "KN" editions of
  Windows: there, install the free Media Feature Pack from Microsoft (Settings > Apps >
  Optional features > Media Feature Pack).
- Videos play with the codecs Windows has: MP4 / MOV (H.264), MKV, AVI, WMV, MP3, AAC,
  WAV... HEVC and AV1 need the extensions from the Microsoft Store.


Where things are kept
---------------------
- Your projects: .mcut files where you save them (new projects default to
  Documents\mCut Projects).
- Settings, keyboard shortcuts, presets and your own effects: %APPDATA%\mCut
  (type %APPDATA%\mCut in the Explorer address bar).

To remove mCut, delete this folder (and %APPDATA%\mCut if you don't want your settings).


Your own effects
----------------
Effects tab > folder button opens the effects folder. Every .hlsl file there is an effect
or transition, reloaded as soon as you save it. README.txt in that folder explains the
format. The button under the list opens https://mcut.idiken.com/effects, where people share
theirs.


If something goes wrong
-----------------------
If mCut closes unexpectedly, a report is written to %TEMP%\mcut-crash.txt. Please include
it when you report the problem.


Licences
--------
THIRD-PARTY-NOTICES.txt lists the open-source libraries mCut is built with and their
licences.
