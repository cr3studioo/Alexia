# Discord

Talk to Alexia in a direct message with your own Discord bot. A bot costs nothing.

## Set it up

1. Open <https://discord.com/developers/applications> and create an application.
2. On its **Bot** page, enable **Message Content Intent**. Without it the connection is refused.
3. On the same page, reset and copy the bot token. Paste it into this plugin's **Bot token**
   setting. It is kept in your computer's keychain.
4. Add the bot to a server you are in (OAuth2, URL generator, scope `bot`), so Discord lets you
   open a direct message with it.
5. Run `alexia-hub pair` and send the pairing code to the bot in a direct message.

## What it does and does not do

- Only direct messages are read and answered. Server channels are ignored, and sending to one is
  refused.
- Only the paired chat is answered. Anybody else who messages the bot gets no reply.
- Attachments up to 10 MB are passed on; larger ones are skipped.
- Replies longer than 2000 characters are split.
- Messages cross Discord's servers. Nothing on this computer is exposed: the connection is
  outbound only.
