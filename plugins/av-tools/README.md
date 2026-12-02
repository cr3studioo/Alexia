# Video and audio

Trim, cut out a part, join, convert, shrink for sending, pull out the sound, change speed or volume,
make a GIF, and add subtitles (burned in, or as a track), all on this computer.

- **ffmpeg is downloaded, not shipped.** The first use fetches one pinned, GPL-licensed build and
  checks its sha256: from [BtbN/FFmpeg-Builds](https://github.com/BtbN/FFmpeg-Builds) on Windows
  (about 205 MB), from [evermeet.cx](https://evermeet.cx/ffmpeg/) on a Mac (about 27 MB).
- **Mac:** evermeet.cx has no Apple Silicon build, so the Intel one runs under Rosetta. If Rosetta
  is not installed, ffmpeg will not start.
- **Fixed commands:** the model gives typed values (times, a format, a size); it never writes an
  ffmpeg command line. Only files in folders you opened.
- **Originals are never overwritten:** each result is a new file beside the source.
- **Subtitles from speech** need something that can transcribe. The sound is heard in 10-second
  pieces, so timings are approximate. The transcriber may keep what it heard in its own history.
- Encoding uses the processor, not the graphics card.
