import math
import sys

import bpy

argv = sys.argv[sys.argv.index("--") + 1 :]
art, skin, out, width, samples = argv[0], argv[1], argv[2], int(argv[3]), int(argv[4])
names = ["tree", "sword", "gate", "kitty", "night"]
STEP = 21.0
GAIN = 0.66

bpy.ops.wm.read_factory_settings(use_empty=True)
sc = bpy.context.scene
sc.render.engine = "CYCLES"
pr = bpy.context.preferences.addons["cycles"].preferences
for kind in ("HIP", "OPTIX", "CUDA"):
    try:
        pr.compute_device_type = kind
        pr.get_devices()
        if any(d.type == kind for d in pr.devices):
            for d in pr.devices:
                d.use = d.type == kind
            sc.cycles.device = "GPU"
            break
    except TypeError:
        continue
sc.cycles.samples = samples
sc.cycles.use_denoising = True
sc.view_settings.view_transform = "Standard"
sc.render.film_transparent = True
sc.render.image_settings.file_format = "PNG"
sc.render.image_settings.color_mode = "RGBA"

mats = {}


def mat(path, glow=0.0):
    key = (path, glow)
    if key in mats:
        return mats[key]
    m = bpy.data.materials.new("m")
    m.use_nodes = True
    nt = m.node_tree
    p = nt.nodes["Principled BSDF"]
    t = nt.nodes.new("ShaderNodeTexImage")
    t.image = bpy.data.images.load(path, check_existing=True)
    t.interpolation = "Closest"
    t.extension = "EXTEND"
    nt.links.new(t.outputs["Color"], p.inputs["Base Color"])
    p.inputs["Roughness"].default_value = 0.95
    p.inputs["Specular IOR Level"].default_value = 0.08
    if glow:
        nt.links.new(t.outputs["Color"], p.inputs["Emission Color"])
        p.inputs["Emission Strength"].default_value = glow
    mats[key] = m
    return m


def box(size, center, tex, parent, uv=None):
    sx, sy, sz = (q / 2 for q in size)
    v = [(x, y, z) for x in (-sx, sx) for y in (-sy, sy) for z in (-sz, sz)]
    f = [(0, 4, 5, 1), (4, 6, 7, 5), (6, 2, 3, 7), (2, 0, 1, 3), (1, 5, 7, 3), (2, 6, 4, 0)]
    me = bpy.data.meshes.new("b")
    me.from_pydata(v, [], f)
    lay = me.uv_layers.new()
    e = 0.004
    for i, poly in enumerate(me.polygons):
        q = [(0, 0), (1, 0), (1, 1), (0, 1)]
        if uv == "cape" and i != 0:
            q = {1: [(1 - e, 0), (1 - e, 0), (1 - e, 1), (1 - e, 1)], 3: [(e, 0), (e, 0), (e, 1), (e, 1)], 4: [(0, 1 - e), (1, 1 - e), (1, 1 - e), (0, 1 - e)], 5: [(1, e), (0, e), (0, e), (1, e)], 2: q}[i]
        elif i == 3:
            q = [(1, 0), (0, 0), (0, 1), (1, 1)]
        for k, li in enumerate(poly.loop_indices):
            lay.data[li].uv = q[k]
        poly.material_index = {0: 0, 1: 1, 2: 0, 3: 1, 4: 2, 5: 2}[i]
    for t in tex:
        me.materials.append(t)
    o = bpy.data.objects.new("b", me)
    bpy.context.collection.objects.link(o)
    o.location = center
    o.parent = parent
    return o


for i, n in enumerate(names):
    root = bpy.data.objects.new(n, None)
    bpy.context.collection.objects.link(root)
    root.location = ((i - (len(names) - 1) / 2) * STEP, 0, 0.22)
    root.rotation_euler = (0, 0, math.radians(-24))
    s = lambda q: mat(f"{skin}/{n}_{q}.png")
    for sg in (-1, 1):
        leg = box((4, 4, 12), (sg * 2.0, sg * 0.9, 6), (s("leg"), s("leg"), s("leg")), root)
        leg.rotation_euler = (math.radians(sg * 7), 0, 0)
        arm = box((3, 4, 12), (sg * 5.6, -sg * 0.8, 18), (s("arm"), s("armside"), s("armtop")), root)
        arm.rotation_euler = (math.radians(-sg * 8), math.radians(-sg * 2), 0)
    box((8, 4, 12), (0, 0, 18), (s("body"), s("bodyside"), s("armtop")), root)
    box((8, 8, 8), (0, 0, 28), (s("headback"), s("headside"), s("headtop")), root)
    pivot = bpy.data.objects.new("p", None)
    bpy.context.collection.objects.link(pivot)
    pivot.parent = root
    pivot.location = (0, -2.15, 24)
    pivot.rotation_euler = (math.radians(-11), 0, 0)
    c = mat(f"{art}/{i + 1}-{n}.png", 0.10)
    box((10, 1, 16), (0, -0.5, -8), (c, c, c), pivot, "cape")

bpy.ops.mesh.primitive_plane_add(size=600, location=(0, 0, -0.02))
bpy.context.object.is_shadow_catcher = True


def area(loc, size, power, col, target=(0, 0, 16)):
    from mathutils import Vector

    d = bpy.data.lights.new("a", "AREA")
    d.size, d.energy, d.color = size, power, col
    o = bpy.data.objects.new("a", d)
    bpy.context.collection.objects.link(o)
    o.location = loc
    o.rotation_euler = (Vector(target) - Vector(loc)).to_track_quat("-Z", "Y").to_euler()


area((-60, -120, 110), 70, 185000 * GAIN, (1.0, 0.965, 0.94))
area((110, -60, 60), 60, 45000 * GAIN, (1.0, 0.90, 0.93))
area((0, 90, 80), 80, 60000 * GAIN, (0.93, 0.90, 1.0))
w = bpy.data.worlds.new("w")
sc.world = w
w.use_nodes = True
w.node_tree.nodes["Background"].inputs[0].default_value = (0.93, 0.88, 0.90, 1)
w.node_tree.nodes["Background"].inputs[1].default_value = 0.62 * GAIN

cam = bpy.data.cameras.new("c")
cam.type = "ORTHO"
wide = STEP * len(names) + 2
high = 47.0
cam.ortho_scale = max(wide, high)
co = bpy.data.objects.new("c", cam)
bpy.context.collection.objects.link(co)
el = math.radians(9)
co.location = (0, -200 * math.cos(el), 13.4 + 200 * math.sin(el))
co.rotation_euler = (math.pi / 2 - el, 0, 0)
sc.camera = co
sc.render.resolution_x = width
sc.render.resolution_y = int(width * high / wide)
sc.render.filepath = out
bpy.ops.render.render(write_still=True)
print("done", sc.render.resolution_x, sc.render.resolution_y, sc.cycles.device)
