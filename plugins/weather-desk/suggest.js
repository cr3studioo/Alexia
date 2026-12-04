// SPDX-License-Identifier: AGPL-3.0-only
/**
 * Pure: a forecast and the owner's events in, the few suggestions worth saying out.
 * `tz` is minutes east of UTC; thresholds are metric whatever `units` shows.
 */

const MIN = 60_000
const HOUR = 3_600_000
const DAY = 86_400_000

const local = (ms, tz) => new Date(ms + tz * MIN)
const dateOf = (ms, tz) => local(ms, tz).toISOString().slice(0, 10)
const clock = (ms, tz) => local(ms, tz).toISOString().slice(11, 16)

export const temp = (c, units) => (units === 'imperial' ? `${Math.round((c * 9) / 5 + 32)}°F` : `${Math.round(c)}°C`)
export const rain = (mm, units) => (units === 'imperial' ? `${(mm / 25.4).toFixed(2)} in` : `${mm.toFixed(1)} mm`)

const ONLINE = /:\/\/|^www\.|\b(zoom|google meet|microsoft teams|teams|webex|skype|online|virtual|phone call)\b/i

export function suggestions({ forecast, events = [], now, tz = 0, units = 'metric', suggest = true }) {
  if (!suggest || !forecast?.hours || !forecast?.daily) return []
  const { hours, daily } = forecast
  const today = dateOf(now, tz)
  const hourNow = local(now, tz).getUTCHours()
  const midnight = Date.parse(`${today}T00:00:00Z`) - tz * MIN
  const out = []

  for (const ev of events) {
    const place = String(ev.location ?? '').trim()
    const start = typeof ev.start === 'number' ? ev.start : Date.parse(ev.start)
    if (!ev.id || ev.allDay || !place || ONLINE.test(place) || !(start > now) || start - now > 2 * DAY) continue
    const wet = hours.some((h) => Math.abs(h.at - start) <= HOUR && h.rainMm >= 0.5 && h.rainChance >= 50)
    if (!wet) continue
    out.push({
      key: `weather:umbrella:${ev.id}`,
      text: `Take an umbrella for ${ev.title ?? 'your event'} at ${clock(start, tz)}: rain likely.`,
      why: 'Rain is forecast within an hour of it.',
      urgency: 'normal',
      notBefore: start - 2 * HOUR,
      dueAt: start,
    })
  }

  // Tonight: this evening to tomorrow 09:00.
  if (hourNow >= 17) {
    const night = hours.filter((h) => h.at >= midnight + 18 * HOUR && h.at <= midnight + 33 * HOUR)
    const low = Math.min(...night.map((h) => h.tempC))
    if (night.length && low <= 0) {
      out.push({
        key: `weather:frost:${today}`,
        text: `Frost tonight (${temp(low, units)}).`,
        why: 'The forecast goes to freezing overnight.',
        urgency: 'low',
        notBefore: midnight + 17 * HOUR,
      })
    }
  }

  const day = daily.find((d) => d.date === today)
  if (day && day.maxC >= 30 && hourNow < 18) {
    out.push({
      key: `weather:hot:${today}`,
      text: `Hot afternoon: ${temp(day.maxC, units)}.`,
      why: 'Today is forecast to reach 30°C or more.',
      urgency: 'low',
      notBefore: midnight + 7 * HOUR,
    })
  }

  const storm = hours.find((h) => h.code >= 95 && h.code <= 99 && h.at > now - HOUR && dateOf(h.at, tz) === today)
  if (storm) {
    out.push({
      key: `weather:storm:${today}`,
      text: `Thunderstorm likely around ${clock(storm.at, tz)}.`,
      why: 'The forecast shows thunderstorms today.',
      urgency: 'normal',
    })
  }

  // One per weekend, keyed by its Saturday: the first of the two mornings that is dry and mild.
  for (const d of daily) {
    const utc = Date.parse(`${d.date}T00:00:00Z`)
    const weekday = new Date(utc).getUTCDay()
    if ((weekday !== 6 && weekday !== 0) || d.maxC < 15 || d.maxC > 26) continue
    const start = utc - tz * MIN
    if (now >= start + 11 * HOUR || start - now > 2 * DAY) continue
    const morning = hours.filter((h) => h.at >= start + 7 * HOUR && h.at <= start + 12 * HOUR)
    if (!morning.length || morning.some((h) => h.rainMm >= 0.1 || h.rainChance >= 30 || h.code >= 95)) continue
    out.push({
      key: `weather:weekend:${weekday === 6 ? d.date : dateOf(utc - DAY, 0)}`,
      text: `${weekday === 6 ? 'Saturday' : 'Sunday'} morning looks dry, up to ${temp(d.maxC, units)}: good for something outdoors.`,
      why: 'A dry, mild weekend morning is forecast.',
      urgency: 'low',
      notBefore: start - 6 * HOUR,
    })
    break
  }

  return out
}
