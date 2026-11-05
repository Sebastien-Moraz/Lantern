//! Sous-surface Wayland pour la vidéo (« option 1 », zéro copie).
//!
//! On crée une `wl_surface` enfant de la fenêtre GPUI, placée *sous* elle. mpv y
//! dessine directement en OpenGL (EGL) ; le compositeur superpose les deux couches :
//! la vidéo en dessous, l'interface GPUI (transparente à l'endroit de la vidéo) au-dessus.
//! Une nouvelle image vidéo ne déclenche donc aucun redessin de GPUI ni aucune copie.
//!
//! On partage la connexion Wayland de GPUI (`Backend::from_foreign_display`) avec
//! notre propre file d'événements, utilisée uniquement par le thread de rendu.

use std::ffi::c_void;

use wayland_backend::client::{Backend, ObjectId};
use wayland_client::protocol::{
    wl_compositor::WlCompositor,
    wl_region::WlRegion,
    wl_registry::{self, WlRegistry},
    wl_subcompositor::WlSubcompositor,
    wl_subsurface::WlSubsurface,
    wl_surface::WlSurface,
};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop};
use wayland_protocols::wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter};

#[repr(C)]
struct WlEglWindow {
    _p: [u8; 0],
}

#[link(name = "wayland-egl")]
unsafe extern "C" {
    fn wl_egl_window_create(surface: *mut c_void, width: i32, height: i32) -> *mut WlEglWindow;
    fn wl_egl_window_resize(win: *mut WlEglWindow, width: i32, height: i32, dx: i32, dy: i32);
    fn wl_egl_window_destroy(win: *mut WlEglWindow);
}

/// Pointeurs de la fenêtre GPUI (`wl_display*`, `wl_surface*`), transmis au thread de rendu.
#[derive(Clone, Copy)]
pub struct WaylandWindow {
    pub display: *mut c_void,
    pub surface: *mut c_void,
}
// Les objets libwayland peuvent être utilisés depuis n'importe quel thread.
unsafe impl Send for WaylandWindow {}

/// Rectangle de la vidéo dans la fenêtre, en pixels logiques, + facteur d'échelle.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Placement {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub scale: f32,
    /// Rayon des coins arrondis du bas (pixels logiques), et quels coins.
    pub radius: f32,
    pub round_left: bool,
    pub round_right: bool,
}

#[derive(Default)]
struct Globals {
    compositor: Option<WlCompositor>,
    subcompositor: Option<WlSubcompositor>,
    viewporter: Option<WpViewporter>,
}

impl Dispatch<WlRegistry, ()> for Globals {
    fn event(
        state: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global { name, interface, version } = event {
            match interface.as_str() {
                "wl_compositor" => state.compositor = Some(registry.bind(name, version.min(4), qh, ())),
                "wl_subcompositor" => state.subcompositor = Some(registry.bind(name, 1, qh, ())),
                "wp_viewporter" => state.viewporter = Some(registry.bind(name, 1, qh, ())),
                _ => {}
            }
        }
    }
}
delegate_noop!(Globals: WlCompositor);
delegate_noop!(Globals: WlSubcompositor);
delegate_noop!(Globals: WlSubsurface);
delegate_noop!(Globals: WlRegion);
delegate_noop!(Globals: WpViewporter);
delegate_noop!(Globals: WpViewport);
delegate_noop!(Globals: ignore WlSurface);

pub struct VideoSurface {
    queue: EventQueue<Globals>,
    globals: Globals,
    compositor: WlCompositor,
    surface: WlSurface,
    subsurface: WlSubsurface,
    viewport: Option<WpViewport>,
    egl_window: *mut WlEglWindow,
    display: *mut c_void,
    applied: Option<Placement>,
    /// Taille du buffer en pixels physiques.
    pub buffer_size: (i32, i32),
    /// Coins du bas à rendre transparents : (rayon en pixels physiques, gauche, droite).
    pub corners: (f32, bool, bool),
}

impl VideoSurface {
    pub fn new(win: WaylandWindow) -> Result<Self, String> {
        let backend = unsafe { Backend::from_foreign_display(win.display as *mut _) };
        let conn = Connection::from_backend(backend);
        let mut queue = conn.new_event_queue::<Globals>();
        let qh = queue.handle();
        let _registry = conn.display().get_registry(&qh, ());
        let mut globals = Globals::default();
        queue.roundtrip(&mut globals).map_err(|e| format!("Wayland : {e}"))?;

        let compositor = globals.compositor.clone().ok_or("wl_compositor absent")?;
        let subcompositor = globals.subcompositor.clone().ok_or("wl_subcompositor absent")?;

        let parent_id = unsafe { ObjectId::from_ptr(WlSurface::interface(), win.surface as *mut _) }
            .map_err(|_| "surface de la fenêtre invalide")?;
        let parent = WlSurface::from_id(&conn, parent_id).map_err(|_| "surface de la fenêtre invalide")?;

        let surface = compositor.create_surface(&qh, ());
        let subsurface = subcompositor.get_subsurface(&surface, &parent, &qh, ());
        subsurface.place_below(&parent);
        // la vidéo se met à jour à son rythme, sans attendre les commits de GPUI
        subsurface.set_desync();
        // les clics traversent la vidéo et vont à GPUI
        let empty = compositor.create_region(&qh, ());
        surface.set_input_region(Some(&empty));
        empty.destroy();
        let viewport = globals.viewporter.as_ref().map(|v| v.get_viewport(&surface, &qh, ()));

        let egl_window = unsafe { wl_egl_window_create(surface.id().as_ptr() as *mut c_void, 16, 16) };
        if egl_window.is_null() {
            return Err("wl_egl_window_create a échoué".into());
        }
        let _ = conn.flush();
        Ok(Self {
            queue,
            globals,
            compositor,
            surface,
            subsurface,
            viewport,
            egl_window,
            display: win.display,
            applied: None,
            buffer_size: (16, 16),
            corners: (0., false, false),
        })
    }

    pub fn wl_display(&self) -> *mut c_void {
        self.display
    }
    pub fn egl_window(&self) -> *mut c_void {
        self.egl_window as *mut c_void
    }

    /// La zone vidéo est connue (sinon rien à dessiner).
    pub fn placed(&self) -> bool {
        self.applied.is_some()
    }

    /// Traite les événements reçus sur notre file (sinon ils s'accumulent).
    pub fn dispatch(&mut self) {
        let _ = self.queue.dispatch_pending(&mut self.globals);
    }

    /// Place et dimensionne la sous-surface. Renvoie `true` si quelque chose a changé.
    /// Les nouveaux réglages s'appliquent au prochain `eglSwapBuffers` (taille) et au
    /// prochain commit de la fenêtre GPUI (position).
    pub fn apply(&mut self, p: Placement) -> bool {
        if self.applied == Some(p) || p.w < 1. || p.h < 1. || p.scale <= 0. {
            return false;
        }
        self.applied = Some(p);
        // Arrondi vers l'extérieur : le débordement est caché sous l'interface GPUI (opaque).
        let (x, y) = (p.x.floor() as i32, p.y.floor() as i32);
        let w = ((p.x + p.w).ceil() as i32 - x).max(1);
        let h = ((p.y + p.h).ceil() as i32 - y).max(1);
        self.subsurface.set_position(x, y);

        let (bw, bh) = match &self.viewport {
            // Buffer en pixels physiques, affiché à la taille logique : net à toutes les échelles.
            Some(vp) => {
                vp.set_destination(w, h);
                (((w as f32) * p.scale).round() as i32, ((h as f32) * p.scale).round() as i32)
            }
            // Sans wp_viewporter : échelle entière seulement.
            None => {
                let s = p.scale.round().max(1.) as i32;
                self.surface.set_buffer_scale(s);
                (w * s, h * s)
            }
        };
        unsafe { wl_egl_window_resize(self.egl_window, bw, bh, 0, 0) };
        self.buffer_size = (bw, bh);

        let r = if p.round_left || p.round_right { p.radius.max(0.) } else { 0. };
        self.corners = (r * bw as f32 / w as f32, p.round_left, p.round_right);

        // La vidéo est opaque (sauf les coins arrondis) : le compositeur peut ignorer
        // ce qu'il y a dessous.
        let qh = self.queue.handle();
        let region = self.compositor.create_region(&qh, ());
        let rc = r.ceil() as i32;
        region.add(0, 0, w, h - rc);
        region.add(rc, h - rc, w - 2 * rc, rc);
        self.surface.set_opaque_region(Some(&region));
        region.destroy();
        true
    }
}

impl Drop for VideoSurface {
    fn drop(&mut self) {
        // Le contexte EGL (et sa surface) doit déjà être détruit.
        unsafe { wl_egl_window_destroy(self.egl_window) };
        if let Some(vp) = self.viewport.take() {
            vp.destroy();
        }
        self.subsurface.destroy();
        self.surface.destroy();
        let _ = self.queue.flush();
    }
}
