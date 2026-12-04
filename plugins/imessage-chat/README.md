# iMessage

Talk to Alexia by texting your own phone number or Apple ID in Messages on your Mac. She reads
only that chat with yourself and writes only there. Group chats and chats with other people are
dropped, never answered.

## Set it up

1. Enter your own number and Apple ID emails, comma-separated, in the plugin's settings.
2. Give **Full Disk Access** to the program that runs the limb's plugins: System Settings,
   Privacy & Security, Full Disk Access. macOS may list it as `node` or `alexia-limb`, and may
   not ask by itself. Until then the State line says "Waiting for Full Disk Access".
3. The first time she answers, allow **Automation** of Messages when macOS asks (System
   Settings, Privacy & Security, Automation).

## What is read

Every two seconds the plugin runs macOS's own `sqlite3`, read-only, on
`~/Library/Messages/chat.db` and looks at rows newer than the last one seen. Rows outside your
chat with yourself are thrown away at once. Attachments of that chat up to 10 MB are passed on.
Message history from before the first look is not read. Only the number of the last row is kept.

## Limits

- Text only is sent back; she cannot send files here.
- A message identical to one she sent in the last ten minutes may be taken for her own echo and
  ignored.
