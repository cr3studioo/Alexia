# Source reader

Reads a YouTube video or a research paper so you can ask about it. No account, no key.

- Videos: captions through yt-dlp, downloaded once from GitHub and pinned by sha256. Without
  captions the audio goes to whatever provides `voice.transcribe` (up to 90 minutes). Turning
  the audio into mp3 needs `ffmpeg` on this computer; it is not downloaded.
- Papers: arXiv or OpenAlex for the details, the open-access PDF through whatever provides
  `document.extract`.
- Kept text is in the plugin's own folder. `source_forget` deletes it.
