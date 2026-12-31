struct Params {
    view_proj: mat4x4<f32>,
    planes: array<vec4<f32>, 6>,
    eye: vec4<f32>,
    origin: vec4<f32>,
    eye_chunk: vec4<i32>,
    hiz: vec4<u32>,
    pages: vec4<u32>,
    levels: array<vec4<u32>, 8>,
};

struct Record {
    min: vec3<f32>,
    offset: u32,
    bounds: array<u32, 2>,
    opaque_len: u32,
    solid_len: u32,
    faces: array<u32, 7>,
    pad: u32,
};

struct Page {
    list: vec2<u32>,
    pad: vec2<u32>,
    commands: vec4<u32>,
};

override phase: u32 = 0u;

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> records: array<Record>;
@group(0) @binding(2) var<storage, read_write> visible: array<u32>;
@group(0) @binding(3) var<storage, read> pages: array<Page>;
@group(0) @binding(4) var<storage, read_write> commands: array<u32>;
@group(0) @binding(5) var<storage, read_write> counts: array<atomic<u32>>;
@group(0) @binding(6) var hiz: texture_2d<f32>;
@group(0) @binding(7) var<storage, read_write> entries: array<vec4<u32>>;
@group(0) @binding(8) var<storage, read_write> blocks: array<vec4<u32>>;
@group(0) @binding(9) var<storage, read> listed: array<u32>;

const STAT_VISIBLE: u32 = 0u;
const STAT_OCCLUDED: u32 = 1u;
const STAT_DRAWS: u32 = 2u;
const STAT_QUADS: u32 = 3u;
const STAT_HIDDEN_QUADS: u32 = 4u;
const FIRST_COUNT: u32 = 5u;
const MARGIN: f32 = 1e-3;
const GROUP: u32 = 256u;
const NO_PAGE: u32 = 0xFFFFFFFFu;

fn in_distance(mn: vec3<f32>) -> bool {
    let reach = params.eye_chunk.z;
    if reach < 0 {
        return true;
    }
    let chunk = vec2<i32>(i32(floor(mn.x / 16.0)), i32(floor(mn.z / 16.0)));
    let d = abs(chunk - params.eye_chunk.xy);
    return max(d.x, d.y) <= reach;
}

fn in_frustum(mn: vec3<f32>, mx: vec3<f32>) -> bool {
    var inside = true;
    for (var i = 0u; i < 6u; i++) {
        let p = params.planes[i];
        let far = select(mn, mx, p.xyz >= vec3<f32>(0.0));
        inside = inside && dot(p.xyz, far) + p.w >= 0.0;
    }
    return inside;
}

fn hiz_dims(level: u32) -> vec2<i32> {
    let pair = params.levels[level >> 1u];
    return vec2<i32>(select(pair.xy, pair.zw, (level & 1u) != 0u));
}

// The texture starts with level 1.
fn hiz_depth(at: vec2<i32>, level: u32) -> f32 {
    let dims = hiz_dims(level);
    return textureLoad(hiz, min(at, dims - 1), i32(level) - 1).r;
}

fn occluded(mn: vec3<f32>, mx: vec3<f32>) -> bool {
    var lo = vec2<f32>(1e30);
    var hi = vec2<f32>(-1e30);
    var nearest = 1.0;
    var behind = false;
    let d = mx - mn;
    let c000 = params.view_proj * vec4<f32>(mn, 1.0);
    let dx = params.view_proj[0] * d.x;
    let dy = params.view_proj[1] * d.y;
    let dz = params.view_proj[2] * d.z;
    for (var i = 0u; i < 8u; i++) {
        var clip = c000;
        if (i & 1u) != 0u {
            clip += dx;
        }
        if (i & 2u) != 0u {
            clip += dy;
        }
        if (i & 4u) != 0u {
            clip += dz;
        }
        behind = behind || clip.w <= 1e-4;
        let ndc = clip.xyz / max(clip.w, 1e-4);
        lo = min(lo, ndc.xy);
        hi = max(hi, ndc.xy);
        nearest = min(nearest, ndc.z);
    }
    if behind || nearest <= 0.0 {
        return false;
    }
    let size = vec2<f32>(params.hiz.xy);
    let p0 = vec2<f32>(lo.x * 0.5 + 0.5, 0.5 - hi.y * 0.5) * size;
    let p1 = vec2<f32>(hi.x * 0.5 + 0.5, 0.5 - lo.y * 0.5) * size;
    let top = size - vec2<f32>(1.0);
    let a = vec2<u32>(clamp(floor(p0), vec2<f32>(0.0), top));
    let b = vec2<u32>(clamp(floor(p1), vec2<f32>(0.0), top));
    let span = max(b.x - a.x, b.y - a.y);
    let coarse = select(0u, firstLeadingBit(span), span > 0u);
    let fine = max(coarse, 1u) - 1u;
    let fits = all((b >> vec2<u32>(fine + 1u)) - (a >> vec2<u32>(fine + 1u)) <= vec2<u32>(1u));
    let level = max(select(coarse, fine, fits), 1u);
    if level >= params.hiz.z {
        return false;
    }
    let ta = vec2<i32>(a >> vec2<u32>(level + 1u));
    let tb = vec2<i32>(b >> vec2<u32>(level + 1u));
    let depth = max(
        max(hiz_depth(ta, level), hiz_depth(vec2<i32>(tb.x, ta.y), level)),
        max(hiz_depth(vec2<i32>(ta.x, tb.y), level), hiz_depth(tb, level)),
    );
    return nearest > depth;
}

fn facing(eye: vec3<f32>, mn: vec3<f32>, mx: vec3<f32>) -> u32 {
    var mask = 1u << 6u;
    mask |= select(0u, 1u, eye.y > mn.y - MARGIN);
    mask |= select(0u, 2u, eye.y < mx.y + MARGIN);
    mask |= select(0u, 4u, eye.z < mx.z + MARGIN);
    mask |= select(0u, 8u, eye.z > mn.z - MARGIN);
    mask |= select(0u, 16u, eye.x > mn.x - MARGIN);
    mask |= select(0u, 32u, eye.x < mx.x + MARGIN);
    return mask;
}

fn bound(slot: u32, side: u32) -> vec3<f32> {
    let word = records[slot].bounds[side];
    let local = vec3<u32>(word & 0xFFu, (word >> 8u) & 0xFFu, (word >> 16u) & 0xFFu);
    return records[slot].min - params.origin.xyz + vec3<f32>(local) - vec3<f32>(16.0);
}

fn masks(slot: u32) -> vec2<u32> {
    let mn = records[slot].min - params.origin.xyz;
    let eye = params.eye.xyz;
    let tight = facing(eye, bound(slot, 0u), bound(slot, 1u));
    return vec2<u32>(tight, facing(eye, mn, mn + vec3<f32>(16.0)));
}

fn shown_at(kind: u32, mask: u32, position: u32) -> bool {
    let order = select(0x6543210u, 0x3560241u, kind == 0u);
    let slot = (order >> (4u * position)) & 0xFu;
    return ((mask >> slot) & 1u) != 0u;
}

fn quads_of(slot: u32, kind: u32, face: u32) -> u32 {
    return (records[slot].faces[face] >> (16u * kind)) & 0xFFFFu;
}

fn shown_quads(slot: u32, kind: u32, mask: u32) -> u32 {
    var quads = 0u;
    for (var face = 0u; face < 7u; face++) {
        if shown_at(kind, mask, face) {
            quads += quads_of(slot, kind, face);
        }
    }
    return quads;
}

fn runs(slot: u32, kind: u32, mask: u32) -> u32 {
    var count = 0u;
    var open = false;
    for (var face = 0u; face < 7u; face++) {
        if quads_of(slot, kind, face) != 0u {
            let shown = shown_at(kind, mask, face);
            count += select(0u, 1u, shown && !open);
            open = shown;
        }
    }
    return count;
}

fn write_runs(slot: u32, kind: u32, mask: u32, first: u32, end: u32) -> u32 {
    var base = records[slot].offset;
    if kind == 1u {
        base += records[slot].opaque_len;
    }
    var at = first;
    var position = 0u;
    var start = 0u;
    var len = 0u;
    var quads = 0u;
    for (var face = 0u; face < 8u; face++) {
        var count = 0u;
        var shown = false;
        if face < 7u {
            count = quads_of(slot, kind, face);
            shown = shown_at(kind, mask, face);
        }
        if face == 7u || (count != 0u && !shown) {
            if len > 0u && at < end {
                let i = at * 5u;
                commands[i] = len * 6u;
                commands[i + 1u] = 1u;
                commands[i + 2u] = 0u;
                commands[i + 3u] = base + start * 4u;
                commands[i + 4u] = slot;
            }
            at += select(0u, 1u, len > 0u);
            quads += len;
            len = 0u;
        } else if count != 0u {
            if len == 0u {
                start = position;
            }
            len += count;
        }
        position += count;
    }
    return quads;
}

fn entry_page(block: u32, i: u32) -> u32 {
    let page = blocks[block].x;
    if page == NO_PAGE || i - pages[page].list.x >= pages[page].list.y {
        return NO_PAGE;
    }
    return page;
}

@compute @workgroup_size(256)
fn test(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    let block = group.x;
    let i = block * GROUP + lane;
    var want = 0u;
    if entry_page(block, i) != NO_PAGE {
        let slot = listed[i];
        if records[slot].solid_len != 0u {
            let mn = bound(slot, 0u);
            let mx = bound(slot, 1u);
            let inside = in_distance(records[slot].min) && in_frustum(mn, mx);
            var draw = false;
            if phase == 0u {
                draw = inside && visible[slot] != 0u;
            } else if phase == 2u {
                draw = inside;
                visible[slot] = select(0u, 1u, inside);
            } else {
                var seen = inside;
                if seen && (params.hiz.w & 1u) != 0u
                    && occluded(mn - vec3<f32>(1.0), mx + vec3<f32>(1.0)) {
                    seen = false;
                    if (params.hiz.w & 2u) != 0u {
                        atomicAdd(&counts[STAT_OCCLUDED], 1u);
                        let mask = masks(slot);
                        let hidden = shown_quads(slot, 0u, mask.x) + shown_quads(slot, 1u, mask.y);
                        atomicAdd(&counts[STAT_HIDDEN_QUADS], hidden);
                    }
                }
                draw = seen && visible[slot] == 0u;
                visible[slot] = select(0u, 1u, seen);
            }
            if draw {
                let mask = masks(slot);
                want = runs(slot, 0u, mask.x) | (runs(slot, 1u, mask.y) << 16u) | 0x80000000u;
            }
        }
    }
    entries[i].y = want;
}

const RUN: u32 = 32u;

@compute @workgroup_size(64)
fn scan_blocks(@builtin(global_invocation_id) id: vec3<u32>) {
    let first = id.x * RUN;
    if first >= params.pages.w {
        return;
    }
    var run = 0u;
    for (var k = 0u; k < RUN; k++) {
        let want = entries[first + k].y;
        entries[first + k].z = run;
        run += (want & 0xFFFFu) | (want & 0x7FFF0000u);
    }
    entries[first].w = run;
}

@compute @workgroup_size(64)
fn scan_pages(@builtin(global_invocation_id) id: vec3<u32>) {
    let page = id.x;
    if page >= params.pages.x {
        return;
    }
    let info = pages[page];
    let first = info.list.x / RUN;
    let count = (info.list.y + RUN - 1u) / RUN;
    var total = vec2<u32>(0u);
    for (var s = first; s < first + count; s++) {
        let sum = entries[s * RUN].w;
        entries[s * RUN].w = total.x;
        entries[s * RUN + 1u].w = total.y;
        total += vec2<u32>(sum & 0xFFFFu, sum >> 16u);
    }
    let cap = params.pages.y;
    let count_set = phase & 1u;
    atomicStore(&counts[FIRST_COUNT + (count_set * 2u) * cap + page], min(total.x, info.commands.y));
    atomicStore(&counts[FIRST_COUNT + (count_set * 2u + 1u) * cap + page], min(total.y, info.commands.w));
}
@compute @workgroup_size(256)
fn write(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    let block = group.x;
    let i = block * GROUP + lane;
    let page = entry_page(block, i);
    if page == NO_PAGE {
        return;
    }
    let entry = entries[i];
    if entry.y == 0u {
        return;
    }
    let slot = listed[i];
    let info = pages[page];
    let base = (phase & 1u) * params.pages.z;
    let mask = masks(slot);
    let start0 = base + info.commands.x;
    let start1 = base + info.commands.z;
    let run = i / RUN * RUN;
    let local = vec2<u32>(entry.z & 0xFFFFu, entry.z >> 16u);
    var quads = write_runs(slot, 0u, mask.x, start0 + entries[run].w + local.x, start0 + info.commands.y);
    quads += write_runs(slot, 1u, mask.y, start1 + entries[run + 1u].w + local.y, start1 + info.commands.w);
    if (params.hiz.w & 2u) != 0u {
        atomicAdd(&counts[STAT_VISIBLE], 1u);
        atomicAdd(&counts[STAT_DRAWS], (entry.y & 0xFFFFu) + ((entry.y >> 16u) & 0x7FFFu));
        atomicAdd(&counts[STAT_QUADS], quads);
    }
}
