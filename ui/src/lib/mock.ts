// Sample rooms for working on the interface in a browser. Development only.
import type { Backend, Cast, Device } from './api';

const zone = (id: string, main: boolean) => ({
  id, input_list: ['spotify', 'net_radio', 'bluetooth', 'usb', 'server', 'tuner', 'airplay', ...(main ? ['hdmi1', 'hdmi2', 'tv'] : ['main_sync']), 'audio1', 'phono', 'tidal'],
  func_list: ['power', 'sleep', 'volume', 'mute', 'scene', 'tone_control', 'enhancer', 'extra_bass', ...(main ? ['sound_program', 'cursor', 'menu', 'subwoofer_volume', 'pure_direct'] : ['balance'])],
  sound_program_list: ['music_video', 'straight', '2ch_stereo'], scene_num: 8, menu_list: ['on_screen', 'menu', 'option', 'home'],
  range_step: [{ id: 'tone_control', min: -12, max: 12, step: 1 }, { id: 'subwoofer_volume', min: -12, max: 12, step: 1 }, { id: 'balance', min: -20, max: 20, step: 1 }, { id: 'actual_volume_db', step: 0.5 }],
});
const status = (power: string, input: string, volume: number) => ({ power, input, volume, max_volume: 161, mute: false, sleep: 0, sound_program: 'straight', enhancer: true, extra_bass: false, pure_direct: false, subwoofer_volume: 0, balance: 0, tone_control: { mode: 'manual', bass: 0, treble: 4 }, actual_volume: { mode: 'db', value: volume / 2 - 80.5 } });
const device = (id: string, address: string, names: [string, string], zones: any, play: any): Device => ({
  id, address, name: names[0], model: 'Receiver', version: '1.8', online: true, zones, zone_names: { main: names[0], zone2: names[1] },
  input_names: { spotify: 'Spotify', tidal: 'TIDAL', tv: 'TV', tuner: 'TUNER' }, program_names: { straight: 'Straight', '2ch_stereo': '2ch Stereo', music_video: 'Music Video' },
  features: { system: { input_list: ['spotify', 'net_radio', 'usb', 'server', 'airplay', 'bluetooth'].map((i) => ({ id: i, play_info_type: 'netusb' })) }, zone: [zone('main', true), zone('zone2', false)] }, play, tuner: null, link: { role: 'none' },
});
const devices = [
  device('A', '192.0.2.11', ['Living room', 'Terrace'], { main: status('on', 'spotify', 93), zone2: status('standby', 'spotify', 60) }, { input: 'spotify', playback: 'play', track: 'Evening light', artist: 'Sample Artist', album: 'First Album', play_time: 74, total_time: 215, attribute: 1 }),
  device('C', '192.0.2.13', ['Bedroom', 'Office'], { main: status('standby', 'tv', 72), zone2: status('standby', 'airplay', 85) }, null),
  device('B', '192.0.2.12', ['Studio', 'Hallway'], { main: status('on', 'airplay', 83), zone2: status('standby', 'airplay', 99) }, { input: 'airplay', playback: 'play' }),
];
let casts: Cast[] = [{ id: 'B', name: 'Studio', state: 'streaming', message: null, zones: ['main'], playing: ['main'] }];
let settings: any = { appearance: 'system', method: 'low_delay', latency_ms: 700, source: null, silence_local: true, close_to_tray: true, volume_keys: true, volume_popup: true, mute_light: true, delays: {}, volumes: {}, scene_names: {}, routines: [] };
const handlers: Record<string, (p: any) => void> = {};
(window as any).mockEvent = (event: string, payload: any) => handlers[event]?.(payload);
const lists: Record<string, any> = {
  'netusb/getRecentInfo': { recent_info: ['Morning walk', 'שיר לדוגמה', 'A much longer track title that has to be cut', 'Quiet hours'].map((text) => ({ input: 'usb', text })) },
  'netusb/getPresetInfo': { preset_info: [{ input: 'spotify', text: 'Evening playlist' }, { input: 'unknown', text: '' }] },
  'tuner/getPresetInfo': { preset_info: [] }, 'netusb/getMcPlaylistName': { name_list: ['Playlist 1', 'Playlist 2'] },
  'netusb/getListInfo': { menu_layer: 1, menu_name: 'USB', max_line: 2, list_info: [{ text: 'Folder', attribute: 2 }, { text: 'Song', attribute: 4 }] },
};
export const mock: Backend = {
  async on(event, handler) { handlers[event] = handler; },
  async call(command, args: any = {}): Promise<any> {
    if (command === 'snapshot') return { devices, speakers: [{ id: 'S', name: 'Entrance', model: 'Speaker', address: '192.0.2.50', unsupported: null }], casts, capture: { Ok: 'Speakers' }, settings, can_mute: true, can_capture: true, can_take_keys: true, desktop: true, version: 'dev' };
    if (command === 'change_settings') return (settings = { ...settings, ...args.patch });
    if (command === 'level') return Math.random() * 0.4;
    if (command === 'sources') return [{ id: 's', name: 'Speakers', is_default: true }];
    if (command === 'cast_room') {
      const old = casts.find((c) => c.id === args.id), zones = new Set(old?.zones);
      args.on ? zones.add(args.zone) : zones.delete(args.zone);
      casts = [...casts.filter((c) => c.id !== args.id), ...(zones.size ? [{ id: args.id, name: args.id, state: 'streaming' as const, message: null, zones: [...zones], playing: [...zones] }] : [])];
      handlers.casts(casts);
      return null;
    }
    if (command === 'stop_all') { casts = []; handlers.casts(casts); return null; }
    if (command !== 'musiccast') return null;
    if (lists[args.path]) return lists[args.path];
    const [where, action] = args.path.split('/'), target = devices.find((d) => d.id === args.id)!, q = Object.fromEntries(args.query);
    const key = action.replace(/^set/, '').toLowerCase();
    if (target.zones[where]) Object.assign(target.zones[where]!, key === 'mute' ? { mute: q.enable === 'true' } : key === 'volume' ? { volume: +q.volume, actual_volume: { mode: 'db', value: +q.volume / 2 - 80.5 } } : key === 'power' ? { power: q.power } : key === 'input' ? { input: q.input } : key === 'sleep' ? { sleep: +q.sleep } : {});
    handlers.hub({ type: 'device', device: structuredClone(target) });
    return { response_code: 0 };
  },
};
