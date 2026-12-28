//! One outer contour for two stacked pages. The compositor clips the spring
//! to this outline, so no second tint, border or blur crosses the join.
use crate::glass::Shape;
use windows::core::*;
use windows::Graphics::{IGeometrySource2D, IGeometrySource2D_Impl};
use windows::Win32::Graphics::Direct2D::{Common::*, *};
use windows::Win32::System::WinRT::Graphics::Direct2D::*;
use windows::UI::Composition::{CompositionPath, CompositionPathGeometry, Compositor};
use windows_numerics::Vector2;

#[implement(IGeometrySource2D, IGeometrySource2DInterop)]
struct Outline {
    dock: Shape,
    page: Shape,
}

pub fn path(c: &Compositor, dock: Shape, page: Shape) -> Result<CompositionPathGeometry> {
    let source: IGeometrySource2D = Outline { dock, page }.into();
    c.CreatePathGeometryWithPath(&CompositionPath::Create(&source)?)
}

/// The off-screen renderer uses the same contour as the compositor.
pub fn geometry(factory: &ID2D1Factory, dock: Shape, page: Shape) -> Result<ID2D1Geometry> {
    Outline { dock, page }.draw(factory)
}

impl IGeometrySource2D_Impl for Outline_Impl {}

impl IGeometrySource2DInterop_Impl for Outline_Impl {
    fn GetGeometry(&self) -> Result<ID2D1Geometry> {
        let factory: ID2D1Factory = unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, None)? };
        self.draw(&factory)
    }

    fn TryGetGeometryUsingFactory(&self, factory: Ref<ID2D1Factory>) -> Result<ID2D1Geometry> {
        self.draw(factory.ok()?)
    }
}

impl Outline {
    fn draw(&self, factory: &ID2D1Factory) -> Result<ID2D1Geometry> {
        let (a, b) = (self.dock.rect, self.page.rect);
        let (near, seam, far) = if a.y < b.y { (a.y, b.y, b.bottom()) } else { (a.bottom(), b.bottom(), b.y) };
        let (cap, end) = (self.dock.radius, self.page.radius);
        let mut corners = Vec::with_capacity(8);
        corners.push((a.x, near, cap));
        corners.push((a.right(), near, cap));
        // Elide collinear points to keep flush edges straight. On a short
        // strip the two shoulders curve out, on a long one they curve in.
        if a.right() != b.right() {
            corners.push((a.right(), seam, cap * 0.72));
            corners.push((b.right(), seam, cap * 0.72));
        }
        corners.push((b.right(), far, end));
        corners.push((b.x, far, end));
        if a.x != b.x {
            corners.push((b.x, seam, cap * 0.72));
            corners.push((a.x, seam, cap * 0.72));
        }
        unsafe {
            let geometry = factory.CreatePathGeometry()?;
            let s = geometry.Open()?;
            let n = corners.len();
            for (i, &(x, y, radius)) in corners.iter().enumerate() {
                let (px, py, _) = corners[(i + n - 1) % n];
                let (nx, ny, _) = corners[(i + 1) % n];
                let r = radius.min(0.5 * ((px - x).abs() + (py - y).abs())).min(0.5 * ((nx - x).abs() + (ny - y).abs()));
                let along = |tx: f32, ty: f32, d: f32| Vector2 { X: x + (tx - x).clamp(-d, d), Y: y + (ty - y).clamp(-d, d) };
                let start = along(px, py, r);
                if i == 0 {
                    s.BeginFigure(start, D2D1_FIGURE_BEGIN_FILLED);
                } else {
                    s.AddLine(start);
                }
                let k = r * 0.44771525;
                s.AddBezier(&D2D1_BEZIER_SEGMENT { point1: along(px, py, k), point2: along(nx, ny, k), point3: along(nx, ny, r) });
            }
            s.EndFigure(D2D1_FIGURE_END_CLOSED);
            s.Close()?;
            geometry.cast()
        }
    }
}
