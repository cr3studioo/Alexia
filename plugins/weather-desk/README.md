# Weather

The forecast for your home or any place, a line in the morning brief, and a few suggestions when
the weather changes your plans: an umbrella for an event you travel to, frost overnight, a hot or
stormy afternoon, a dry weekend morning.

Weather data by [Open-Meteo.com](https://open-meteo.com/) (CC BY 4.0). Open-Meteo is free for
non-commercial use and needs no key.

## What leaves this computer

- Coordinates sent to Open-Meteo are rounded to 2 decimals (about 1 km).
- A place name (your home, or one you ask about) is sent to Open-Meteo's geocoding API to find it.
- Calendar events and location history are read here and are not sent.

## Settings

- **Home**: a town or city name. It is looked up once and the result is kept by the plugin.
- **Home latitude and longitude**: optional. With both set, they are used instead of the name.
- With neither, the place you spent longest at in the last 30 days is used, if something here keeps
  a location history.
- **Units**: metric or imperial.
- **Weather suggestions**: on or off.

Suggestions use the home forecast, also for events held elsewhere.
