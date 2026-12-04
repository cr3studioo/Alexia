// SPDX-License-Identifier: AGPL-3.0-only
/** Open-Meteo: free, no key. Everything returned is metric, in the P7-01 `weather.forecast` shape. */

const FORECAST = 'https://api.open-meteo.com/v1/forecast'
const GEOCODE = 'https://geocoding-api.open-meteo.com/v1/search'
const TIMEOUT_MS = 10_000
const HOUR = 3_600_000

/** About 1 km: coordinates are rounded to this before a forecast request. */
export const round = (n) => Math.round(n * 100) / 100

async function getJson(url, deps) {
  const doFetch = deps.fetch ?? ((...a) => globalThis.fetch(...a))
  const res = await doFetch(url, { signal: AbortSignal.timeout(TIMEOUT_MS) })
  if (!res.ok) throw new Error(`Open-Meteo answered ${res.status}.`)
  return res.json()
}

/** The next `hours` hours (from the current one) and four days. */
export async function forecast(lat, lon, hours = 24, deps = {}) {
  const query = new URLSearchParams({
    latitude: String(round(lat)),
    longitude: String(round(lon)),
    hourly: 'temperature_2m,precipitation,precipitation_probability,wind_speed_10m,weather_code',
    daily: 'temperature_2m_min,temperature_2m_max,precipitation_sum',
    timezone: 'auto',
    timeformat: 'unixtime',
    forecast_days: '4',
  })
  const data = await getJson(`${FORECAST}?${query}`, deps)
  const h = data.hourly
  const d = data.daily
  if (!Array.isArray(h?.time) || !Array.isArray(d?.time)) throw new Error('Open-Meteo sent no forecast.')
  const now = deps.now ?? Date.now()
  const offset = data.utc_offset_seconds ?? 0
  const all = h.time.map((t, i) => ({
    at: t * 1000,
    tempC: h.temperature_2m[i],
    rainMm: h.precipitation[i] ?? 0,
    rainChance: h.precipitation_probability[i] ?? 0,
    windKmh: h.wind_speed_10m[i],
    code: h.weather_code[i],
  }))
  return {
    hours: all.filter((x) => x.at > now - HOUR && x.tempC != null).slice(0, hours),
    daily: d.time.map((t, i) => ({
      // The day's own local date: its midnight shifted by the place's offset.
      date: new Date((t + offset) * 1000).toISOString().slice(0, 10),
      minC: d.temperature_2m_min[i],
      maxC: d.temperature_2m_max[i],
      rainMm: d.precipitation_sum[i] ?? 0,
    })),
  }
}

/** The first match for a place name, or undefined. */
export async function geocode(name, deps = {}) {
  const query = new URLSearchParams({ name, count: '1', language: 'en', format: 'json' })
  const hit = (await getJson(`${GEOCODE}?${query}`, deps)).results?.[0]
  return hit ? { name: hit.name, lat: hit.latitude, lon: hit.longitude } : undefined
}

const WMO = {
  0: 'clear', 1: 'mostly clear', 2: 'partly cloudy', 3: 'overcast', 45: 'fog', 48: 'freezing fog',
  51: 'light drizzle', 53: 'drizzle', 55: 'heavy drizzle', 56: 'freezing drizzle', 57: 'freezing drizzle',
  61: 'light rain', 63: 'rain', 65: 'heavy rain', 66: 'freezing rain', 67: 'freezing rain',
  71: 'light snow', 73: 'snow', 75: 'heavy snow', 77: 'snow grains',
  80: 'light showers', 81: 'showers', 82: 'heavy showers', 85: 'snow showers', 86: 'heavy snow showers',
  95: 'thunderstorm', 96: 'thunderstorm with hail', 99: 'thunderstorm with hail',
}

/** A WMO weather code in a few English words. */
export const describe = (code) => WMO[code] ?? 'unsettled'
