# WhatsApp

Talk to Alexia in your own WhatsApp **Message yourself** chat. She takes messages from that
chat only and writes there only. Messages in any other chat are dropped, never answered.

## Link it

1. Enter your number in international form in the plugin's settings.
2. Press **Link my phone**. A code appears under **State**.
3. On your phone: WhatsApp → Linked devices → Link a device → Link with phone number. Type the code.
4. Run `alexia-hub pair` and send the six-digit code it shows for `whatsapp` to yourself.

## What linking means

Alexia becomes a *linked device* of your account, like WhatsApp Web (through the Baileys
library). WhatsApp delivers your messages to a linked device; this plugin discards everything
outside your own chat. The link's keys are kept in the plugin's own folder: anyone who can read
that folder can act as your linked device.

**This is not an official WhatsApp API.** WhatsApp may block automated linked devices, or the
account that uses them. Use it only if you accept that risk.

## Unlink

Press **Unlink**: the device is removed and its keys are deleted. You can also remove it on your
phone under Linked devices. Deleting the plugin deletes the keys; remove the device on your
phone too.
