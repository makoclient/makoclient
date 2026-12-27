// One box, `BoxInstance` in entity_boxes.rs.
struct BoxIn {
    @location(0) p0: vec3<f32>,
    @location(1) p1: vec3<f32>,
    @location(2) p2: vec3<f32>,
    @location(3) p3: vec3<f32>,
    @location(4) p4: vec3<f32>,
    @location(5) p5: vec3<f32>,
    @location(6) p6: vec3<f32>,
    @location(7) p7: vec3<f32>,
    // Places across the sheet 0 to 3.
    @location(8) u_low: vec4<f32>,
    // Places across 4 and 5, then the first two lines down.
    @location(9) u_high_v: vec4<f32>,
    // The third line down, then extra.
    @location(10) v_extra: vec3<f32>,
    @location(11) light_low: vec4<f32>,
    // Lights 4 and 5.
    @location(12) light_high: vec2<f32>,
    @location(13) color: vec4<f32>,
    @location(14) mirror: f32,
    @location(15) lamp: vec4<f32>,
};

// The order in which the client draws the sides, `DRAW_ORDER`.
const DRAW_ORDER: array<u32, 6> = array<u32, 6>(3u, 2u, 4u, 5u, 0u, 1u);
// The corners of the six faces, `FACE_POINTS`.
const FACE_POINTS: array<u32, 24> = array<u32, 24>(
    0u, 1u, 3u, 2u,
    5u, 4u, 6u, 7u,
    4u, 0u, 2u, 6u,
    1u, 5u, 7u, 3u,
    4u, 5u, 1u, 0u,
    2u, 3u, 7u, 6u,
);
// Which of the six places across the sheet are the left and right side of each face.
const FACE_SIDES: array<vec2<u32>, 6> = array<vec2<u32>, 6>(
    vec2<u32>(1u, 2u),
    vec2<u32>(4u, 5u),
    vec2<u32>(0u, 1u),
    vec2<u32>(2u, 4u),
    vec2<u32>(1u, 2u),
    vec2<u32>(2u, 3u),
);

@vertex
fn vs_box(@builtin(vertex_index) index: u32, b: BoxIn) -> VertexOut {
    var draw_order = DRAW_ORDER;
    let face = draw_order[index / 4u];
    let corner = index % 4u;
    var points = array<vec3<f32>, 8>(b.p0, b.p1, b.p2, b.p3, b.p4, b.p5, b.p6, b.p7);
    var across = array<f32, 6>(
        b.u_low.x, b.u_low.y, b.u_low.z, b.u_low.w, b.u_high_v.x, b.u_high_v.y,
    );
    var lights = array<f32, 6>(
        b.light_low.x, b.light_low.y, b.light_low.z, b.light_low.w,
        b.light_high.x, b.light_high.y,
    );
    var face_points = FACE_POINTS;
    var face_sides = FACE_SIDES;
    let mirrored = b.mirror > 0.5;
    // A mirrored box swaps its two side faces and turns every face round.
    var sides = face_sides[face];
    if mirrored && (face == 2u || face == 3u) {
        sides = face_sides[5u - face];
    }
    let right = (corner == 1u || corner == 2u) != mirrored;
    let u = across[select(sides.x, sides.y, right)];
    var v: f32;
    if face < 4u {
        v = select(b.u_high_v.w, b.v_extra.x, corner >= 2u);
    } else {
        v = select(b.u_high_v.z, b.u_high_v.w, (corner >= 2u) != (face == 5u));
    }
    let lit = min(b.color.rgb * lights[face], vec3<f32>(1.0));
    return placed(
        points[face_points[index]],
        vec2<f32>(u, v),
        vec4<f32>(lit, b.color.a),
        b.v_extra.yz,
        b.lamp,
    );
}
