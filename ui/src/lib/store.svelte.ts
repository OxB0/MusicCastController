import { artwork, frequency, inputIcon, inputName } from './names';
import { backend, type Capture, type Cast, type Device, type HubEvent, type Keyed, type RoomRef, type Settings, type Snapshot, type Speaker } from './api';

export type Room = { key: string; device: Device; zone: string; name: string };

export const app = $state({
  devices: {} as Record<string, Device>,
  speakers: {} as Record<string, Speaker>,
  casts: [] as Cast[],
  capture: null as Capture,
  settings: {} as Settings,
  caps: { mute: false, capture: false, keys: false, desktop: false, version: '' },
  selected: '',
  toast: '',
  systemDark: true,
  /** What the volume keys last changed. */
  keyed: [] as Keyed[],
  /** Bumped when a list on a device changed: `${deviceId}:${list}`. */
  revision: {} as Record<string, number>,
  /** Rooms with a change on its way, so the slider does not jump back. */
  pending: {} as Record<string, { volume: number; until: number }>,
});

const dark = matchMedia('(prefers-color-scheme: dark)');
app.systemDark = dark.matches;
dark.addEventListener('change', () => (app.systemDark = dark.matches));
export const theme = () => (app.settings.appearance === 'light' || app.settings.appearance === 'dark' ? app.settings.appearance : app.systemDark ? 'dark' : 'light');

export const roomKey = (device: string, zone: string) => `${device}/${zone}`;

export function rooms(): Room[] {
  const list: Room[] = [];
  for (const device of Object.values(app.devices)) {
    for (const zone of Object.keys(device.zones)) {
      const name = device.zone_names[zone] || (zone === 'main' ? device.name : `${device.name} ${zone}`);
      list.push({ key: roomKey(device.id, zone), device, zone, name });
    }
  }
  return list.sort((a, b) => a.device.address.localeCompare(b.device.address, undefined, { numeric: true }) || a.zone.localeCompare(b.zone));
}

/** The chosen room, or until one is chosen, one that is in use. */
export const selectedRoom = () => {
  const list = rooms();
  return list.find((r) => r.key === app.selected) ?? list.find((r) => r.device.zones[r.zone]?.power === 'on') ?? list[0];
};

const HUES = [28, 200, 305, 85, 155, 262, 350, 120];
/** Every room keeps its own colour. */
export const hueOf = (room: Room) => HUES[Math.max(0, rooms().findIndex((r) => r.key === room.key)) % HUES.length];

const CAST_TEXT = { connecting: 'Connecting…', starting: 'Connecting…', streaming: 'Playing this computer', reconnecting: 'Reconnecting…', stopped: '' };

/** A connection alone is not sound: the room must be on and set to it too. */
export const castState = (cast: Cast, zone = '') => (cast.state === 'streaming' && zone && !cast.playing.includes(zone) ? 'starting' : cast.state);

/** Everything the interface says about a room right now. */
export function describe(room: Room) {
  const { device } = room;
  const status = device.zones[room.zone] ?? {};
  const on = status.power === 'on';
  const cast = castFor(device.id, room.zone);
  const state = cast && castState(cast, room.zone);
  const network = device.features?.system?.input_list?.find((i: any) => i.id === status.input)?.play_info_type === 'netusb';
  const play = on && !cast && network && device.play?.input === status.input ? device.play : null;
  const tuner = on && status.input === 'tuner' && device.tuner?.band ? device.tuner : null;
  const source = inputName(device, status.input);
  const title = !on && !cast ? '' : cast ? 'Computer audio' : tuner ? tuner.rds?.program_service || frequency(tuner.band, tuner[tuner.band]?.freq ?? 0) : play?.track || source;
  const detail = !on && !cast ? '' : state ? CAST_TEXT[state] : [play?.artist, play?.album].filter(Boolean).join(' · ') || (title === source ? '' : source);
  return {
    status, on, cast, play, source, title, detail,
    connecting: !!state && state !== 'streaming',
    playing: state === 'streaming' || play?.playback === 'play',
    art: play?.albumart_url ? artwork(device, play.albumart_url) : '',
    icon: cast ? 'computer' : on ? inputIcon(status.input) : 'speaker',
    max: status.max_volume || 161,
    linked: !!device.link?.role && device.link.role !== 'none' && (device.link.role === 'client' || device.link.client_list?.length > 0),
  };
}
export const castFor = (id: string, zone?: string) =>
  app.casts.find((c) => c.id === id && (zone === undefined || c.zones.includes(zone)));
/** Receivers that are MusicCast devices appear as rooms, not twice. */
export const otherSpeakers = () => {
  const known = new Set(Object.values(app.devices).map((d) => d.address));
  return Object.values(app.speakers).filter((s) => !known.has(s.address));
};

let toastTimer = 0;
export function say(text: string) {
  app.toast = text;
  clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => (app.toast = ''), 6000);
}

/** Run a command, showing any failure to the user. */
export async function run<T>(command: string, args?: Record<string, unknown>): Promise<T | undefined> {
  try {
    return await backend.call<T>(command, args);
  } catch (error) {
    say(String(error));
  }
}

type Params = Record<string, string | number | boolean>;
const asQuery = (params: Params) => Object.entries(params).map(([k, v]) => [k, String(v)]);

/** Ask a receiver something; failures stay quiet and return undefined. */
export async function ask(id: string, path: string, params: Params = {}): Promise<any> {
  try {
    return await backend.call('musiccast', { id, path, query: asQuery(params) });
  } catch {
    return undefined;
  }
}
export const tell = (id: string, path: string, params: Params = {}) => run<any>('musiccast', { id, path, query: asQuery(params) });
export const tellRoom = (room: Room, command: string, params: Params) => tell(room.device.id, `${room.zone}/${command}`, params);

/** Volume drags send at most one request at a time, always ending on the last value. */
const wanted = new Map<string, number>();
const sending = new Set<string>();
export async function setVolume(room: Room, volume: number) {
  app.pending[room.key] = { volume, until: Date.now() + 2500 };
  wanted.set(room.key, volume);
  if (sending.has(room.key)) return;
  sending.add(room.key);
  try {
    for (let next = wanted.get(room.key); next !== undefined; next = wanted.get(room.key)) {
      wanted.delete(room.key);
      if (!(await tellRoom(room, 'setVolume', { volume: next }))) {
        wanted.delete(room.key);
        delete app.pending[room.key];
      }
    }
  } finally {
    sending.delete(room.key);
  }
}
export function shownVolume(room: Room): number {
  const pending = app.pending[room.key];
  return pending ? pending.volume : (room.device.zones[room.zone]?.volume ?? 0);
}

/** Volume in dB, following the slider while it is being dragged. */
export function decibels(room: Room): string {
  const status = room.device.zones[room.zone];
  const actual = status?.actual_volume;
  const steps = shownVolume(room);
  if (typeof actual?.value !== 'number') return String(steps);
  const range = room.device.features?.zone?.find((z: any) => z.id === room.zone)?.range_step ?? [];
  const step = range.find((r: any) => r.id === `actual_volume_${status?.actual_volume?.mode ?? 'db'}`)?.step ?? 0.5;
  return (actual.value + (steps - (status?.volume ?? steps)) * step).toFixed(1);
}

export async function change(patch: Partial<Settings>) {
  Object.assign(app.settings, patch);
  const saved = await run<Settings>('change_settings', { patch });
  if (saved) app.settings = saved;
}

export const castRoom = (room: Room, on: boolean) => run('cast_room', { id: room.device.id, zone: room.zone, on });
export const link = (room: Room, members: RoomRef[]) => run('link', { id: room.device.id, zone: room.zone, rooms: members });

export async function start() {
  await backend.on<HubEvent>('hub', (event) => {
    if (event.type === 'device') {
      if (!event.device.features) return;
      app.devices[event.device.id] = event.device;
      for (const zone of Object.keys(event.device.zones)) {
        const key = roomKey(event.device.id, zone);
        const pending = app.pending[key];
        if (pending && (Date.now() > pending.until || event.device.zones[zone]?.volume === pending.volume)) delete app.pending[key];
      }
    } else if (event.type === 'progress') {
      const device = app.devices[event.id];
      if (device?.play) device.play.play_time = event.seconds;
    } else {
      const key = `${event.id}:${event.list}`;
      app.revision[key] = (app.revision[key] ?? 0) + 1;
    }
  });
  await backend.on<Speaker>('speaker', (speaker) => (app.speakers[speaker.id] = speaker));
  await backend.on<Cast[]>('casts', (casts) => (app.casts = casts));
  await backend.on<Capture>('capture', (capture) => (app.capture = capture));
  await backend.on<Settings>('settings', (settings) => (app.settings = settings));
  await backend.on<string>('notice', say);
  await backend.on<Keyed[]>('volume', (keyed) => {
    for (const { id, zone, volume } of keyed) {
      if (zone && volume !== null) app.pending[roomKey(id, zone)] = { volume, until: Date.now() + 2500 };
    }
    app.keyed = keyed;
  });
  const snapshot = await backend.call<Snapshot>('snapshot');
  for (const device of snapshot.devices) app.devices[device.id] = device;
  for (const speaker of snapshot.speakers) app.speakers[speaker.id] = speaker;
  app.casts = snapshot.casts;
  app.capture = snapshot.capture;
  app.settings = snapshot.settings;
  app.caps = { mute: snapshot.can_mute, capture: snapshot.can_capture, keys: snapshot.can_take_keys, desktop: snapshot.desktop, version: snapshot.version };
}
