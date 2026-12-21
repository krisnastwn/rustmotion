//! Real 3D (like `@remotion/three`, without a GPU): triangle meshes, an OBJ loader, a
//! perspective camera and diffuse + ambient lighting, rendered by depth-sorting the
//! triangles into the 2D scene. Good for logos, product shots and simple shapes;
//! it is not a full game engine (no textures, shadows or intersecting meshes).

use std::path::Path;
use std::sync::Arc;

use crate::node::{group, Color, Node, Shape};

/// A 3D vector.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

pub const fn vec3(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3 { x, y, z }
}

impl Vec3 {
    pub fn add(self, o: Vec3) -> Vec3 {
        vec3(self.x + o.x, self.y + o.y, self.z + o.z)
    }
    pub fn sub(self, o: Vec3) -> Vec3 {
        vec3(self.x - o.x, self.y - o.y, self.z - o.z)
    }
    pub fn scale(self, k: f32) -> Vec3 {
        vec3(self.x * k, self.y * k, self.z * k)
    }
    pub fn dot(self, o: Vec3) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    pub fn cross(self, o: Vec3) -> Vec3 {
        vec3(self.y * o.z - self.z * o.y, self.z * o.x - self.x * o.z, self.x * o.y - self.y * o.x)
    }
    pub fn length(self) -> f32 {
        self.dot(self).sqrt()
    }
    pub fn normalize(self) -> Vec3 {
        let l = self.length();
        if l > 0.0 { self.scale(1.0 / l) } else { self }
    }
}

/// A 4×4 matrix (row-major, column vectors).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat4(pub [[f32; 4]; 4]);

impl Mat4 {
    pub const IDENTITY: Mat4 = Mat4([[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]);

    pub fn mul(&self, o: &Mat4) -> Mat4 {
        let mut r = [[0.0; 4]; 4];
        for (i, row) in r.iter_mut().enumerate() {
            for (j, v) in row.iter_mut().enumerate() {
                *v = (0..4).map(|k| self.0[i][k] * o.0[k][j]).sum();
            }
        }
        Mat4(r)
    }
    pub fn translate(t: Vec3) -> Mat4 {
        let mut m = Self::IDENTITY;
        m.0[0][3] = t.x;
        m.0[1][3] = t.y;
        m.0[2][3] = t.z;
        m
    }
    pub fn scale(s: Vec3) -> Mat4 {
        let mut m = Self::IDENTITY;
        m.0[0][0] = s.x;
        m.0[1][1] = s.y;
        m.0[2][2] = s.z;
        m
    }
    /// Rotation around X, Y, Z (degrees), applied in that order.
    pub fn rotate(deg: Vec3) -> Mat4 {
        let (sx, cx) = deg.x.to_radians().sin_cos();
        let (sy, cy) = deg.y.to_radians().sin_cos();
        let (sz, cz) = deg.z.to_radians().sin_cos();
        let rx = Mat4([[1.0, 0.0, 0.0, 0.0], [0.0, cx, -sx, 0.0], [0.0, sx, cx, 0.0], [0.0, 0.0, 0.0, 1.0]]);
        let ry = Mat4([[cy, 0.0, sy, 0.0], [0.0, 1.0, 0.0, 0.0], [-sy, 0.0, cy, 0.0], [0.0, 0.0, 0.0, 1.0]]);
        let rz = Mat4([[cz, -sz, 0.0, 0.0], [sz, cz, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]);
        rz.mul(&ry).mul(&rx)
    }
    pub fn point(&self, p: Vec3) -> Vec3 {
        let m = &self.0;
        vec3(
            m[0][0] * p.x + m[0][1] * p.y + m[0][2] * p.z + m[0][3],
            m[1][0] * p.x + m[1][1] * p.y + m[1][2] * p.z + m[1][3],
            m[2][0] * p.x + m[2][1] * p.y + m[2][2] * p.z + m[2][3],
        )
    }
}

/// Triangle mesh. Cheap to clone.
#[derive(Clone, Debug)]
pub struct Mesh {
    pub vertices: Arc<Vec<Vec3>>,
    /// Triangles as vertex indices, counter-clockwise when seen from outside.
    pub triangles: Arc<Vec<[u32; 3]>>,
}

impl Mesh {
    pub fn new(vertices: Vec<Vec3>, triangles: Vec<[u32; 3]>) -> Self {
        Self { vertices: Arc::new(vertices), triangles: Arc::new(triangles) }
    }

    /// Box centred on the origin.
    pub fn cube(size: f32) -> Self {
        let h = size / 2.0;
        let v = (0..8).map(|i| vec3(if i & 1 == 0 { -h } else { h }, if i & 2 == 0 { -h } else { h }, if i & 4 == 0 { -h } else { h })).collect();
        let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
        let t = quads.iter().flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]).collect();
        Self::new(v, t)
    }

    /// UV sphere.
    pub fn sphere(radius: f32, segments: u32, rings: u32) -> Self {
        let (seg, rings) = (segments.max(3), rings.max(2));
        let mut v = Vec::new();
        for r in 0..=rings {
            let phi = std::f32::consts::PI * r as f32 / rings as f32;
            for s in 0..seg {
                let th = std::f32::consts::TAU * s as f32 / seg as f32;
                v.push(vec3(radius * phi.sin() * th.cos(), -radius * phi.cos(), radius * phi.sin() * th.sin()));
            }
        }
        let mut t = Vec::new();
        for r in 0..rings {
            for s in 0..seg {
                let a = r * seg + s;
                let b = r * seg + (s + 1) % seg;
                let (c, d) = (a + seg, b + seg);
                if r > 0 {
                    t.push([a, c, b]);
                }
                if r + 1 < rings {
                    t.push([b, c, d]);
                }
            }
        }
        Self::new(v, t)
    }

    /// Torus (ring) in the XZ plane.
    pub fn torus(radius: f32, tube: f32, segments: u32, sides: u32) -> Self {
        let (seg, sides) = (segments.max(3), sides.max(3));
        let mut v = Vec::new();
        for i in 0..seg {
            let u = std::f32::consts::TAU * i as f32 / seg as f32;
            for j in 0..sides {
                let w = std::f32::consts::TAU * j as f32 / sides as f32;
                let r = radius + tube * w.cos();
                v.push(vec3(r * u.cos(), tube * w.sin(), r * u.sin()));
            }
        }
        let mut t = Vec::new();
        for i in 0..seg {
            for j in 0..sides {
                let a = i * sides + j;
                let b = ((i + 1) % seg) * sides + j;
                let c = ((i + 1) % seg) * sides + (j + 1) % sides;
                let d = i * sides + (j + 1) % sides;
                t.push([a, d, b]);
                t.push([b, d, c]);
            }
        }
        Self::new(v, t)
    }

    /// Flat square in the XZ plane (a floor), facing up (+Y). It is split into a grid so
    /// depth sorting against objects standing on it stays correct.
    pub fn plane(size: f32) -> Self {
        let n = 12u32;
        let h = size / 2.0;
        let mut v = Vec::new();
        for i in 0..=n {
            for j in 0..=n {
                v.push(vec3(-h + size * j as f32 / n as f32, 0.0, -h + size * i as f32 / n as f32));
            }
        }
        let mut t = Vec::new();
        for i in 0..n {
            for j in 0..n {
                let a = i * (n + 1) + j;
                let (b, c, d) = (a + 1, a + n + 1, a + n + 2);
                t.push([a, c, b]);
                t.push([b, c, d]);
            }
        }
        Self::new(v, t)
    }

    /// Parse a Wavefront OBJ (vertices and faces; polygons are fanned into triangles).
    pub fn parse_obj(src: &str) -> Result<Self, String> {
        let mut v = Vec::new();
        let mut t = Vec::new();
        for (n, line) in src.lines().enumerate() {
            let mut it = line.split_whitespace();
            match it.next() {
                Some("v") => {
                    let c: Vec<f32> = it.take(3).map(|x| x.parse().map_err(|_| format!("line {}: bad vertex", n + 1))).collect::<Result<_, _>>()?;
                    if c.len() < 3 {
                        return Err(format!("line {}: vertex needs x y z", n + 1));
                    }
                    v.push(vec3(c[0], c[1], c[2]));
                }
                Some("f") => {
                    let idx: Vec<u32> = it
                        .map(|tok| {
                            let i: i64 = tok.split('/').next().unwrap_or("").parse().map_err(|_| format!("line {}: bad face", n + 1))?;
                            let i = if i < 0 { v.len() as i64 + i } else { i - 1 };
                            if i < 0 || i >= v.len() as i64 {
                                return Err(format!("line {}: face index out of range", n + 1));
                            }
                            Ok(i as u32)
                        })
                        .collect::<Result<_, String>>()?;
                    for k in 1..idx.len().saturating_sub(1) {
                        t.push([idx[0], idx[k], idx[k + 1]]);
                    }
                }
                _ => {}
            }
        }
        if t.is_empty() {
            return Err("OBJ has no faces".into());
        }
        Ok(Self::new(v, t))
    }

    pub fn load_obj(path: impl AsRef<Path>) -> Result<Self, String> {
        let p = path.as_ref();
        let s = std::fs::read_to_string(p).map_err(|e| format!("failed to read {}: {e}", p.display()))?;
        Self::parse_obj(&s).map_err(|e| format!("{}: {e}", p.display()))
    }

    /// Scale and centre the mesh so it fits in a cube of `size` around the origin.
    pub fn normalized(&self, size: f32) -> Mesh {
        let (mut lo, mut hi) = (vec3(f32::MAX, f32::MAX, f32::MAX), vec3(f32::MIN, f32::MIN, f32::MIN));
        for p in self.vertices.iter() {
            lo = vec3(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
            hi = vec3(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
        }
        let c = lo.add(hi).scale(0.5);
        let ext = hi.sub(lo);
        let k = size / ext.x.max(ext.y).max(ext.z).max(1e-6);
        Mesh { vertices: Arc::new(self.vertices.iter().map(|p| p.sub(c).scale(k)).collect()), triangles: self.triangles.clone() }
    }
}

/// A mesh placed in the scene.
#[derive(Clone, Debug)]
pub struct Object3d {
    pub mesh: Mesh,
    pub color: Color,
    pub position: Vec3,
    /// Degrees around X, Y, Z.
    pub rotation: Vec3,
    pub scale: Vec3,
    /// Draw the triangle edges (wireframe look) in this colour.
    pub wireframe: Option<Color>,
    /// Draw back faces too (for open meshes such as planes).
    pub double_sided: bool,
}

impl Object3d {
    pub fn new(mesh: Mesh, color: Color) -> Self {
        Self { mesh, color, position: Vec3::default(), rotation: Vec3::default(), scale: vec3(1.0, 1.0, 1.0), wireframe: None, double_sided: false }
    }
    pub fn at(mut self, x: f32, y: f32, z: f32) -> Self {
        self.position = vec3(x, y, z);
        self
    }
    pub fn rotate(mut self, x: f32, y: f32, z: f32) -> Self {
        self.rotation = vec3(x, y, z);
        self
    }
    pub fn scaled(mut self, s: f32) -> Self {
        self.scale = vec3(s, s, s);
        self
    }
    pub fn wireframe(mut self, c: Color) -> Self {
        self.wireframe = Some(c);
        self
    }
    pub fn double_sided(mut self) -> Self {
        self.double_sided = true;
        self
    }
    fn matrix(&self) -> Mat4 {
        Mat4::translate(self.position).mul(&Mat4::rotate(self.rotation)).mul(&Mat4::scale(self.scale))
    }
}

/// A perspective camera looking at a point (Y is up).
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub position: Vec3,
    pub target: Vec3,
    /// Vertical field of view in degrees.
    pub fov: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self { position: vec3(0.0, 0.0, 5.0), target: Vec3::default(), fov: 50.0 }
    }
}

/// A 3D scene rendered to 2D nodes (see [`Scene3d::render`]).
#[derive(Clone, Debug)]
pub struct Scene3d {
    pub camera: Camera,
    pub objects: Vec<Object3d>,
    /// Direction the light shines *from* (normalised automatically).
    pub light: Vec3,
    pub light_color: Color,
    /// Ambient light 0..1.
    pub ambient: f32,
}

impl Default for Scene3d {
    fn default() -> Self {
        Self { camera: Camera::default(), objects: Vec::new(), light: vec3(-0.5, 1.0, 0.8), light_color: Color::WHITE, ambient: 0.3 }
    }
}

impl Scene3d {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn camera(mut self, position: Vec3, target: Vec3, fov: f32) -> Self {
        self.camera = Camera { position, target, fov };
        self
    }
    pub fn light(mut self, from: Vec3, ambient: f32) -> Self {
        self.light = from;
        self.ambient = ambient.clamp(0.0, 1.0);
        self
    }
    pub fn add(mut self, o: Object3d) -> Self {
        self.objects.push(o);
        self
    }

    /// Render into the viewport (x, y, w, h) of the 2D scene.
    pub fn render(&self, x: f32, y: f32, w: f32, h: f32) -> Node {
        let cam = &self.camera;
        let fwd = cam.target.sub(cam.position).normalize();
        let right = fwd.cross(vec3(0.0, 1.0, 0.0)).normalize();
        let right = if right.length() < 1e-6 { vec3(1.0, 0.0, 0.0) } else { right };
        let up = right.cross(fwd);
        let focal = (h / 2.0) / (cam.fov.to_radians() / 2.0).tan();
        let light = self.light.normalize();
        let near = 0.01;
        struct Tri {
            depth: f32,
            pts: [(f32, f32); 3],
            color: Color,
            edge: Option<Color>,
        }
        let mut tris: Vec<Tri> = Vec::new();
        for o in &self.objects {
            let m = o.matrix();
            let world: Vec<Vec3> = o.mesh.vertices.iter().map(|p| m.point(*p)).collect();
            for t in o.mesh.triangles.iter() {
                let [a, b, c] = t.map(|i| world[i as usize]);
                let mut n = b.sub(a).cross(c.sub(a)).normalize();
                let centre = a.add(b).add(c).scale(1.0 / 3.0);
                let to_cam = cam.position.sub(centre);
                if n.dot(to_cam) < 0.0 {
                    if !o.double_sided {
                        continue;
                    }
                    n = n.scale(-1.0);
                }
                // Camera space: x right, y up, z forward.
                let cs = |p: Vec3| {
                    let d = p.sub(cam.position);
                    (d.dot(right), d.dot(up), d.dot(fwd))
                };
                let (ca, cb, cc) = (cs(a), cs(b), cs(c));
                if ca.2 < near || cb.2 < near || cc.2 < near {
                    continue;
                }
                let proj = |p: (f32, f32, f32)| (x + w / 2.0 + p.0 / p.2 * focal, y + h / 2.0 - p.1 / p.2 * focal);
                let diffuse = n.dot(light).max(0.0);
                let k = (self.ambient + (1.0 - self.ambient) * diffuse).clamp(0.0, 1.0);
                let lc = self.light_color;
                let shade = |c: u8, l: u8| (c as f32 * k * l as f32 / 255.0).round().clamp(0.0, 255.0) as u8;
                let color = Color::rgba(shade(o.color.r, lc.r), shade(o.color.g, lc.g), shade(o.color.b, lc.b), o.color.a);
                tris.push(Tri { depth: (ca.2 + cb.2 + cc.2) / 3.0, pts: [proj(ca), proj(cb), proj(cc)], color, edge: o.wireframe });
            }
        }
        // Painter's algorithm: far triangles first.
        tris.sort_by(|a, b| b.depth.total_cmp(&a.depth));
        group(tris.into_iter().map(|t| Node::Shape {
            shape: Shape::Polygon(t.pts.to_vec()),
            fill: Some(t.color.into()),
            // A hairline in the same colour hides the anti-aliasing seams between triangles.
            stroke: Some((t.edge.unwrap_or(t.color).into(), if t.edge.is_some() { 1.5 } else { 0.6 })),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meshes_and_obj() {
        assert_eq!(Mesh::cube(1.0).triangles.len(), 12);
        assert_eq!(Mesh::torus(1.0, 0.3, 8, 6).triangles.len(), 96);
        let s = Mesh::sphere(1.0, 8, 4);
        assert!(s.vertices.iter().all(|v| (v.length() - 1.0).abs() < 1e-4));
        let obj = Mesh::parse_obj("v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nf 1/1 2/2 3/3 4/4\n").unwrap();
        assert_eq!(obj.triangles.as_slice(), &[[0, 1, 2], [0, 2, 3]]);
        assert!(Mesh::parse_obj("v 0 0 0\nf 1 2 3\n").is_err());
    }

    #[test]
    fn closed_meshes_face_outwards() {
        // Every triangle's normal points away from the centre.
        for m in [Mesh::cube(1.0), Mesh::sphere(1.0, 12, 8), Mesh::torus(1.0, 0.3, 12, 8)] {
            for t in m.triangles.iter() {
                let [a, b, c] = t.map(|i| m.vertices[i as usize]);
                let n = b.sub(a).cross(c.sub(a));
                let centre = a.add(b).add(c).scale(1.0 / 3.0);
                // For the torus, "outwards" is away from the tube's centre line.
                let core = if m.triangles.len() == 192 { let k = vec3(centre.x, 0.0, centre.z).normalize(); centre.sub(k) } else { centre };
                assert!(n.dot(core) > 0.0, "inward face {t:?}");
            }
        }
        let p = Mesh::plane(2.0);
        let [a, b, c] = p.triangles[0].map(|i| p.vertices[i as usize]);
        assert!(b.sub(a).cross(c.sub(a)).y > 0.0, "floor faces up");
    }

    #[test]
    fn cube_faces_camera_and_is_shaded() {
        // Looking straight at a cube: only the front face (2 triangles) is visible.
        let scene = Scene3d::new().camera(vec3(0.0, 0.0, 5.0), Vec3::default(), 50.0).add(Object3d::new(Mesh::cube(1.0), Color::rgb(200, 0, 0)));
        let Node::Group { children, .. } = scene.render(0.0, 0.0, 200.0, 200.0) else { panic!() };
        assert_eq!(children.len(), 2);
        let mut pm = tiny_skia::Pixmap::new(200, 200).unwrap();
        let ctx = crate::Ctx { frame: 0, global_frame: 0, sub: 0.0, fps: 30.0, width: 200, height: 200, duration: 1, props: Default::default() };
        crate::render::draw(&group(children), &mut pm, tiny_skia::Transform::identity(), 1.0, &ctx);
        let c = pm.pixel(100, 100).unwrap();
        assert!(c.red() > 100 && c.red() < 200 && c.green() == 0, "lit but not fully: {c:?}");
        assert_eq!(pm.pixel(5, 5).unwrap().alpha(), 0);
    }
}
