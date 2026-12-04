# Webhooks

Lets Alexia call your own webhooks, and only the ones you list. Each call is a request to the
outside world, so she asks first unless you have trusted it.

## Setup

In the plugin's settings, write one webhook per line:

    lights = http://192.168.1.20:8123/api/webhook/abc123
    notify = https://hook.eu2.make.com/abc123

The address carries its own key, as these services do. Treat the whole line as a password.
Adding a separate authorization header is not supported.

## What is allowed

- `https` addresses on the public internet.
- A private or loopback IP address you wrote yourself, over `http` or `https` (Home Assistant on
  your network). A name that resolves to a private address, such as `homeassistant.local`, is
  refused: write the IP address.
- Redirects are not followed. A call gives up after 10 seconds, and at most 2 KiB of the reply
  is read, as untrusted text.

## Cost

| Service | Webhook step |
|---|---|
| Zapier | paid on their side |
| IFTTT | paid on their side |
| Make | free |
| n8n (self-hosted) | free |
| Home Assistant | free |
