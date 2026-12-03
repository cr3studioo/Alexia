# Now playing

Tells Alexia what music is playing on this computer, so she can react to it.

- Provides `music.now` (tool `now`, read-only): `{playing, title?, artist?, app?, since?}`.
- Windows: reads the system media session with one PowerShell process.
- Mac: asks Spotify and Music, only when they are running. No other app.
- No audio is read, and nothing about what is playing is logged or stored.
