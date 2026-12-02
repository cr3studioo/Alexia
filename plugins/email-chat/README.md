# Email

Write to Alexia by email and get the answer in the same thread. She has her own mailbox; she
takes mail only from your addresses and writes only to them. This is not access to your mail.

## Set it up

1. Make a new Gmail account for Alexia.
2. Turn on 2-Step Verification for it, then create an app password.
3. In that account's Gmail settings, make sure IMAP is on.
4. In the plugin's settings, enter her address, the app password and your own addresses
   (comma-separated).
5. Run `alexia-hub pair`, and mail the code it shows for `email` from your address to hers. Send
   the code alone: no signature, nothing else in the body.

## Who is believed

Anyone can write your address in `From`. A mail is taken only when the receiving server says it
passed DKIM or SPF for your address's domain, and never when DMARC failed. Everything else is
ignored without an answer. All new mail in her mailbox is marked read; nothing is moved.

Other providers work only if they offer IMAP on port 993 and SMTP over TLS on port 465, and name
themselves in `Authentication-Results` with the domain of the IMAP server.
