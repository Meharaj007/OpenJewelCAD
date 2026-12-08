use super::{
    export_model, load_scene, save_scene, ArcFeature, BooleanFeature, BooleanOperation,
    LineFeature, MeshExportFormat, OpenPolylineFeature, PatternFeature, PatternMode,
    PolygonProfile, PrimitiveKind, PrimitiveModel, SceneDocument, SceneLayerData, SceneObjectData,
    SceneObjectName, TransformParams, DEFAULT_SCENE_LAYER_ID, MAX_SCENE_LAYERS,
};
use eframe::egui::{self, Color32, Pos2, Sense, Shape, Stroke, Vec2};
use openjewelcad_cad_ffi::TriangleMesh;
use rfd::FileDialog;
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const MAX_RECENT_PROJECTS: usize = 12;
// Matrix/Rhino theme colors
const MATRIX_BG: Color32 = Color32::from_rgb(0, 15, 0);
const MATRIX_PANEL: Color32 = Color32::from_rgb(0, 25, 0);
const MATRIX_CARD: Color32 = Color32::from_rgb(0, 35, 0);
const MATRIX_EDGE: Color32 = Color32::from_rgb(0, 60, 0);
const MATRIX_GREEN: Color32 = Color32::from_rgb(0, 255, 70);
const MATRIX_GREEN_DIM: Color32 = Color32::from_rgb(0, 180, 50);
const MATRIX_GREEN_BRIGHT: Color32 = Color32::from_rgb(100, 255, 100);
const MATRIX_TEXT: Color32 = Color32::from_rgb(180, 255, 180);
const MATRIX_TEXT_DIM: Color32 = Color32::from_rgb(80, 200, 80);
const MATRIX_SELECTION: Color32 = Color32::from_rgb(0, 200, 40);
const MATRIX_WARNING: Color32 = Color32::from_rgb(255, 180, 0);
const MATRIX_ERROR: Color32 = Color32::from_rgb(255, 60, 60);
const MAX_SCENE_HISTORY_STEPS: usize = 48;

// Backward compatibility aliases
const SURFACE: Color32 = MATRIX_PANEL;
const CARD: Color32 = MATRIX_CARD;
const EDGE: Color32 = MATRIX_EDGE;
const ACCENT: Color32 = MATRIX_GREEN;

pub(super) fn launch() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([1000.0, 680.0]),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };

    eframe::run_native(
        "Open Jewel CAD",
        options,
        Box::new(|creation_context| {
            let mut visuals = egui::Visuals::dark();
            visuals.panel_fill = MATRIX_BG;
            visuals.window_fill = MATRIX_PANEL;
            visuals.extreme_bg_color = MATRIX_BG;
            visuals.selection.bg_fill = MATRIX_SELECTION;
            visuals.selection.stroke = Stroke::new(1.0, MATRIX_GREEN_BRIGHT);
            visuals.hyperlink_color = MATRIX_GREEN;
            visuals.widgets.noninteractive.bg_fill = MATRIX_CARD;
            visuals.widgets.inactive.bg_fill = MATRIX_CARD;
            visuals.widgets.hovered.bg_fill = Color32::from_rgb(0, 50, 0);
            visuals.widgets.active.bg_fill = Color32::from_rgb(0, 70, 0);
            visuals.widgets.open.bg_fill = MATRIX_PANEL;
            visuals.override_text_color = Some(MATRIX_TEXT);
            visuals.warn_fg_color = MATRIX_WARNING;
            visuals.error_fg_color = MATRIX_ERROR;
            creation_context.egui_ctx.set_visuals(visuals);

            // Set monospace font for that terminal/matrix feel
            // Use "Hack" which is egui's built-in monospace font
            let mut fonts = egui::FontDefinitions::default();
            fonts.families.get_mut(&egui::FontFamily::Proportional).map(|v| {
                v.insert(0, "Hack".to_owned());
            });
            creation_context.egui_ctx.set_fonts(fonts);

            Ok(Box::new(CadApp::new()))
        }),
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AppPage {
    ProjectManager,
    Editor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ViewPreset {
    Isometric,
    Top,
    Front,
    Right,
    Custom,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ViewportLayout {
    Single,
    Four,
}

#[derive(Clone, Copy)]
struct ViewportCameraState {
    preset: ViewPreset,
    // Current (interpolated) values
    yaw: f32,
    elevation: f32,
    zoom: f32,
    pan: Vec2,
    // Target values for smooth interpolation
    target_yaw: f32,
    target_elevation: f32,
    target_zoom: f32,
    target_pan: Vec2,
}

impl ViewportCameraState {
    fn for_preset(preset: ViewPreset) -> Self {
        let (yaw, elevation) = match preset {
            ViewPreset::Top => (0.0, 1.55),
            ViewPreset::Front => (0.0, 0.0),
            ViewPreset::Right => (std::f32::consts::FRAC_PI_2, 0.0),
            ViewPreset::Isometric | ViewPreset::Custom => (0.65, 0.42),
        };
        Self {
            preset,
            yaw,
            elevation,
            zoom: 1.0,
            pan: Vec2::ZERO,
            target_yaw: yaw,
            target_elevation: elevation,
            target_zoom: 1.0,
            target_pan: Vec2::ZERO,
        }
    }
    fn snap_to_target(&mut self) {
        self.yaw = self.target_yaw;
        self.elevation = self.target_elevation;
        self.zoom = self.target_zoom;
        self.pan = self.target_pan;
    }
    fn lerp_towards_target(&mut self, speed: f32, dt: f32) {
        let t = 1.0 - (-dt * speed).exp();
        self.yaw += (self.target_yaw - self.yaw) * t;
        self.elevation += (self.target_elevation - self.elevation) * t;
        self.zoom += (self.target_zoom - self.zoom) * t;
        self.pan += (self.target_pan - self.pan) * t;
    }
    fn orbit_target(&mut self, delta_yaw: f32, delta_elevation: f32) {
        // Only allow orbit in perspective/custom views (Rhino behavior)
        if matches!(self.preset, ViewPreset::Isometric | ViewPreset::Custom) {
            self.target_yaw += delta_yaw;
            self.target_elevation = (self.target_elevation + delta_elevation).clamp(-1.55, 1.55);
            self.preset = ViewPreset::Custom;
        }
    }
    fn pan_target(&mut self, delta: Vec2) {
        self.target_pan += delta;
    }
    fn zoom_target(&mut self, factor: f32) {
        self.target_zoom = (self.target_zoom * factor).clamp(0.25, 4.0);
    }
}

#[derive(Clone, Copy)]
struct SelectionDrag {
    view_index: usize,
    start: Pos2,
    additive: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InteractionMode {
    Select,
    Place,
    Copy,
}

#[derive(Clone)]
struct CopySession {
    source_objects: Vec<SceneObjectData>,
    base_point_mm: Option<[f64; 3]>,
}

#[derive(Default)]
struct CopyViewportPreview {
    objects: Vec<SceneItem>,
    selected_ids: BTreeSet<u64>,
    base_point_mm: Option<[f64; 3]>,
    target_point_mm: Option<[f64; 3]>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum CurveDrawingMode {
    #[default]
    Points,
    Rectangle,
}

#[derive(Clone)]
struct CurveDraft {
    kind: PrimitiveKind,
    drawing_mode: CurveDrawingMode,
    view_index: usize,
    plane_right: [f64; 3],
    plane_up: [f64; 3],
    points_mm: Vec<[f64; 3]>,
}

impl CurveDraft {
    fn local_point(&self, point_mm: [f64; 3]) -> [f64; 2] {
        let origin = self.points_mm[0];
        let relative = std::array::from_fn(|axis| point_mm[axis] - origin[axis]);
        [
            dot_f64(relative, self.plane_right),
            dot_f64(relative, self.plane_up),
        ]
    }

    fn project_to_plane(&self, point_mm: [f64; 3]) -> [f64; 3] {
        let origin = self.points_mm[0];
        let [coordinate_u, coordinate_v] = self.local_point(point_mm);
        std::array::from_fn(|axis| {
            origin[axis]
                + self.plane_right[axis] * coordinate_u
                + self.plane_up[axis] * coordinate_v
        })
    }

    fn ellipse_axes(&self) -> Option<(f64, f64, [f64; 2], [f64; 2])> {
        if self.points_mm.len() < 3 {
            return None;
        }
        let major = self.local_point(self.points_mm[1]);
        let radius_x = major[0].hypot(major[1]);
        if !radius_x.is_finite() || radius_x <= 1e-8 {
            return None;
        }
        let axis_u = [major[0] / radius_x, major[1] / radius_x];
        let axis_v = [-axis_u[1], axis_u[0]];
        let minor = self.local_point(self.points_mm[2]);
        let radius_y = (minor[0] * axis_v[0] + minor[1] * axis_v[1]).abs();
        (radius_y.is_finite() && radius_y > 1e-8).then_some((radius_x, radius_y, axis_u, axis_v))
    }

    fn rectangle_profile_points(&self) -> Option<[[f64; 2]; 4]> {
        if self.points_mm.len() != 2 {
            return None;
        }
        let opposite = self.local_point(self.points_mm[1]);
        if opposite.iter().any(|value| !value.is_finite())
            || opposite[0].abs() <= 1e-8
            || opposite[1].abs() <= 1e-8
        {
            return None;
        }
        Some([[0.0, 0.0], [opposite[0], 0.0], opposite, [0.0, opposite[1]]])
    }

    fn arc_geometry(&self) -> Option<(f64, ArcFeature)> {
        if self.points_mm.len() != 3 {
            return None;
        }
        let start = self.local_point(self.points_mm[1]);
        let end = self.local_point(self.points_mm[2]);
        let radius = start[0].hypot(start[1]);
        if !radius.is_finite() || radius <= 1e-8 || end[0].hypot(end[1]) <= 1e-8 {
            return None;
        }
        let start_angle = start[1].atan2(start[0]).to_degrees();
        let end_angle = end[1].atan2(end[0]).to_degrees();
        let sweep_angle = (end_angle - start_angle).rem_euclid(360.0);
        if sweep_angle <= 1e-7 || sweep_angle >= 360.0 - 1e-7 {
            return None;
        }
        ArcFeature::new(start_angle, sweep_angle)
            .ok()
            .map(|arc| (radius, arc))
    }

    fn can_finish(&self) -> bool {
        if self.drawing_mode == CurveDrawingMode::Rectangle {
            return self.kind == PrimitiveKind::PolylineCurve
                && self.rectangle_profile_points().is_some();
        }
        match self.kind {
            PrimitiveKind::LineCurve => self.points_mm.len() == 2,
            PrimitiveKind::OpenPolylineCurve => (2..=64).contains(&self.points_mm.len()),
            PrimitiveKind::PolylineCurve => (3..=64).contains(&self.points_mm.len()),
            PrimitiveKind::CircleCurve => {
                if self.points_mm.len() != 2 {
                    return false;
                }
                let radius = self.local_point(self.points_mm[1]);
                radius[0].hypot(radius[1]) > 1e-8
            }
            PrimitiveKind::EllipseCurve => {
                self.points_mm.len() == 3 && self.ellipse_axes().is_some()
            }
            PrimitiveKind::ArcCurve => self.arc_geometry().is_some(),
            _ => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GumballMode {
    Move,
    Rotate,
    Scale,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GumballHandle {
    MoveAxis(usize),
    MovePlane(usize, usize),
    RotateAxis(usize),
    ScaleAxis(usize),
}

struct GumballTransformDrag {
    handle: GumballHandle,
    last_pointer: Pos2,
    pivot_world_mm: [f64; 3],
    before: Vec<SceneObjectData>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SnapKind {
    None,
    Grid,
    CurveVertex,
    CurveMidpoint,
    CurveCenter,
    CurveEdge,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ObjectSnapSettings {
    endpoint: bool,
    midpoint: bool,
    center: bool,
}

#[derive(Clone, Copy)]
struct SnappedPoint {
    position_mm: [f64; 3],
    kind: SnapKind,
}

#[derive(Clone)]
struct SceneItem {
    data: SceneObjectData,
    mesh: PreviewMesh,
    analysis: Option<ShapeAnalysis>,
    layer_visible: bool,
    layer_locked: bool,
    layer_color_rgb: [u8; 3],
}

impl SceneItem {
    fn is_visible(&self) -> bool {
        self.data.visible && self.layer_visible
    }

    fn is_selectable(&self) -> bool {
        self.is_visible() && !self.layer_locked && !self.data.locked
    }
}

fn expand_scene_selection_to_groups(
    scene_objects: &[SceneItem],
    selected_ids: &BTreeSet<u64>,
) -> BTreeSet<u64> {
    let mut expanded: BTreeSet<_> = scene_objects
        .iter()
        .filter(|item| selected_ids.contains(&item.data.id) && item.is_selectable())
        .map(|item| item.data.id)
        .collect();
    let selected_group_ids: BTreeSet<_> = scene_objects
        .iter()
        .filter(|item| expanded.contains(&item.data.id))
        .filter_map(|item| item.data.group_id)
        .collect();
    expanded.extend(
        scene_objects
            .iter()
            .filter(|item| item.is_selectable())
            .filter(|item| {
                item.data
                    .group_id
                    .is_some_and(|id| selected_group_ids.contains(&id))
            })
            .map(|item| item.data.id),
    );
    expanded
}

#[derive(Clone)]
enum SceneEdit {
    Add {
        index: usize,
        object: SceneObjectData,
    },
    AddMany {
        objects: Vec<SceneObjectData>,
    },
    Delete {
        index: usize,
        object: SceneObjectData,
    },
    DeleteMany {
        objects: Vec<(usize, SceneObjectData)>,
    },
    Replace {
        before: SceneObjectData,
        after: SceneObjectData,
    },
    ReplaceMany {
        changes: Vec<(SceneObjectData, SceneObjectData)>,
    },
    ChangeLayers {
        changes: Vec<(u64, u64, u64)>,
    },
    SetVisibility {
        changes: Vec<(u64, bool, bool)>,
    },
    RenameObjects {
        changes: Vec<(u64, SceneObjectName, SceneObjectName)>,
    },
    SetGroup {
        changes: Vec<(u64, Option<u64>, Option<u64>)>,
    },
    SetObjectLock {
        changes: Vec<(u64, bool, bool)>,
    },
    Move {
        deltas: Vec<(u64, [f64; 3])>,
    },
}

#[derive(Clone)]
enum SceneHistoryEdit {
    Objects(SceneEdit),
    DeleteLayer {
        index: usize,
        layer: SceneLayerData,
        was_active: bool,
    },
}

impl SceneEdit {
    fn apply(&self, scene_objects: &mut Vec<SceneItem>, forward: bool) {
        match self {
            Self::Add { index, object } => {
                if forward {
                    insert_scene_object(scene_objects, *index, *object);
                } else {
                    remove_scene_object(scene_objects, object.id);
                }
            }
            Self::AddMany { objects } => {
                if forward {
                    for object in objects {
                        insert_scene_object(scene_objects, scene_objects.len(), *object);
                    }
                } else {
                    for object in objects.iter().rev() {
                        remove_scene_object(scene_objects, object.id);
                    }
                }
            }
            Self::Delete { index, object } => {
                if forward {
                    remove_scene_object(scene_objects, object.id);
                } else {
                    insert_scene_object(scene_objects, *index, *object);
                }
            }
            Self::DeleteMany { objects } => {
                if forward {
                    for (_, object) in objects {
                        remove_scene_object(scene_objects, object.id);
                    }
                } else {
                    for (index, object) in objects {
                        insert_scene_object(scene_objects, *index, *object);
                    }
                }
            }
            Self::Replace { before, after } => {
                let target = if forward { *after } else { *before };
                if let Some(index) = scene_objects
                    .iter()
                    .position(|item| item.data.id == target.id)
                {
                    scene_objects[index] = scene_item_from_model(target);
                }
            }
            Self::ReplaceMany { changes } => {
                for (before, after) in changes {
                    let target = if forward { *after } else { *before };
                    if let Some(index) = scene_objects
                        .iter()
                        .position(|item| item.data.id == target.id)
                    {
                        scene_objects[index] = scene_item_from_model(target);
                    }
                }
            }
            Self::ChangeLayers { changes } => {
                for (id, before_layer, after_layer) in changes {
                    if let Some(item) = scene_objects.iter_mut().find(|item| item.data.id == *id) {
                        item.data.layer_id = if forward { *after_layer } else { *before_layer };
                    }
                }
            }
            Self::SetVisibility { changes } => {
                for (id, before_visible, after_visible) in changes {
                    if let Some(item) = scene_objects.iter_mut().find(|item| item.data.id == *id) {
                        item.data.visible = if forward {
                            *after_visible
                        } else {
                            *before_visible
                        };
                    }
                }
            }
            Self::RenameObjects { changes } => {
                for (id, before_name, after_name) in changes {
                    if let Some(item) = scene_objects.iter_mut().find(|item| item.data.id == *id) {
                        item.data.name = if forward { *after_name } else { *before_name };
                    }
                }
            }
            Self::SetGroup { changes } => {
                for (id, before_group, after_group) in changes {
                    if let Some(item) = scene_objects.iter_mut().find(|item| item.data.id == *id) {
                        item.data.group_id = if forward { *after_group } else { *before_group };
                    }
                }
            }
            Self::SetObjectLock { changes } => {
                for (id, before_locked, after_locked) in changes {
                    if let Some(item) = scene_objects.iter_mut().find(|item| item.data.id == *id) {
                        item.data.locked = if forward {
                            *after_locked
                        } else {
                            *before_locked
                        };
                    }
                }
            }
            Self::Move { deltas } => {
                let direction = if forward { 1.0 } else { -1.0 };
                for (id, delta) in deltas {
                    if let Some(item) = scene_objects.iter_mut().find(|item| item.data.id == *id) {
                        translate_scene_item(item, delta.map(|amount| amount * direction));
                    }
                }
            }
        }
    }
}

fn insert_scene_object(scene_objects: &mut Vec<SceneItem>, index: usize, object: SceneObjectData) {
    if scene_objects.iter().any(|item| item.data.id == object.id) {
        return;
    }
    let index = index.min(scene_objects.len());
    scene_objects.insert(index, scene_item_from_model(object));
}

fn remove_scene_object(scene_objects: &mut Vec<SceneItem>, id: u64) {
    if let Some(index) = scene_objects.iter().position(|item| item.data.id == id) {
        scene_objects.remove(index);
    }
}

fn duplicate_scene_object_data(
    source_objects: &[SceneObjectData],
    next_object_id: u64,
    next_group_id: u64,
    delta_mm: [f64; 3],
) -> Result<(Vec<SceneObjectData>, u64, u64), Box<dyn Error>> {
    if delta_mm.iter().any(|delta| !delta.is_finite()) {
        return Err("copy offset values must be finite".into());
    }
    let mut next_id = next_object_id;
    let mut next_group = next_group_id;
    let mut group_map = BTreeMap::new();
    let mut copies = Vec::with_capacity(source_objects.len());
    for source in source_objects {
        let mut transform = source.model.transform;
        for axis in 0..3 {
            let sign = if transform.mirror_axes[axis] {
                -1.0
            } else {
                1.0
            };
            transform.translation_mm[axis] += delta_mm[axis] * sign;
        }
        let model = source.model.with_transform(transform)?;
        let id = next_id;
        next_id = id
            .checked_add(1)
            .ok_or("scene object ID space is exhausted")?;
        let group_id = if let Some(source_group_id) = source.group_id {
            let copied_group_id = if let Some(group_id) = group_map.get(&source_group_id) {
                *group_id
            } else {
                let group_id = next_group;
                next_group = group_id
                    .checked_add(1)
                    .ok_or("scene group ID space is exhausted")?;
                group_map.insert(source_group_id, group_id);
                group_id
            };
            Some(copied_group_id)
        } else {
            None
        };
        copies.push(SceneObjectData {
            id,
            model,
            layer_id: source.layer_id,
            visible: true,
            locked: source.locked,
            name: source.name.copied_from(id),
            group_id,
        });
    }
    Ok((copies, next_id, next_group))
}

struct CadApp {
    page: AppPage,
    scene_objects: Vec<SceneItem>,
    next_object_id: u64,
    next_group_id: u64,
    selected_object_id: Option<u64>,
    selected_object_ids: BTreeSet<u64>,
    interaction_mode: InteractionMode,
    copy_session: Option<CopySession>,
    curve_draft: Option<CurveDraft>,
    curve_drawing_mode: CurveDrawingMode,
    scene_layers: Vec<SceneLayerData>,
    layer_name_drafts: BTreeMap<u64, String>,
    object_name_drafts: BTreeMap<u64, String>,
    next_scene_layer_id: u64,
    active_layer_id: u64,
    dragging_object_id: Option<u64>,
    dragging_gumball_handle: Option<GumballHandle>,
    gumball_mode: GumballMode,
    gumball_transform_drag: Option<GumballTransformDrag>,
    pending_drag_start: Option<Vec<(u64, [f64; 3])>>,
    undo_stack: Vec<SceneHistoryEdit>,
    redo_stack: Vec<SceneHistoryEdit>,
    selection_drag: Option<SelectionDrag>,
    kind: PrimitiveKind,
    parameters_mm: [f64; 3],
    profile: PolygonProfile,
    profile_rectangle_mm: [f64; 2],
    profile_polygon_sides: usize,
    profile_polygon_radius_mm: f64,
    revolve_inner_radius_mm: f64,
    revolve_outer_radius_mm: f64,
    revolve_height_mm: f64,
    arc: ArcFeature,
    line: LineFeature,
    open_polyline: OpenPolylineFeature,
    extrusion_direction: [f64; 3],
    revolution_angle_deg: f64,
    transform: TransformParams,
    material_density_g_cm3: f64,
    analysis: Option<ShapeAnalysis>,
    project_path: String,
    recent_projects: Vec<PathBuf>,
    project_folder: Option<PathBuf>,
    folder_projects: Vec<PathBuf>,
    folder_filter: String,
    viewports: [ViewportCameraState; 4],
    viewport_layout: ViewportLayout,
    active_view: usize,
    wireframe: bool,
    grid_snap_enabled: bool,
    object_snaps: ObjectSnapSettings,
    grid_snap_spacing_mm: f64,
    tessellation_linear_deflection_mm: f64,
    tessellation_angular_deflection_rad: f64,
    navigation_smooth_speed: f32,
    command_line: String,
    command_palette_open: bool,
    palette_focus_pending: bool,
    new_project_confirm_open: bool,
    tool_search: String,
    boolean_enabled: bool,
    boolean_operation: BooleanOperation,
    tool_kind: PrimitiveKind,
    tool_parameters_mm: [f64; 3],
    tool_transform: TransformParams,
    array_enabled: bool,
    array_mode: PatternMode,
    array_copies: u32,
    array_step_mm: [f64; 3],
    array_angle_step_deg: f64,
    preview_mesh: Option<PreviewMesh>,
    status: String,
    status_is_error: bool,
}

#[derive(Clone, Copy)]
struct ShapeAnalysis {
    length_mm: f64,
    volume_mm3: f64,
    surface_area_mm2: f64,
    center_of_mass_mm: [f64; 3],
    valid: bool,
    bounds_mm: [f64; 6],
}

impl CadApp {
    fn new() -> Self {
        let (status, status_is_error) = match openjewelcad_cad_ffi::Kernel::from_environment() {
            Ok(_) => (
                "OCCT kernel ready. Create or open a project to begin.".into(),
                false,
            ),
            Err(error) => (format!("CAD kernel unavailable: {error}"), true),
        };
        let recent_projects = load_recent_projects();
        let project_folder = recent_projects
            .first()
            .and_then(|path| path.parent().map(Path::to_path_buf));
        let folder_projects = project_folder
            .as_deref()
            .and_then(|folder| scan_project_folder(folder).ok())
            .unwrap_or_default();
        Self {
            page: AppPage::ProjectManager,
            scene_objects: Vec::new(),
            next_object_id: 1,
            next_group_id: 1,
            scene_layers: vec![SceneLayerData::default_layer()],
            layer_name_drafts: BTreeMap::new(),
            object_name_drafts: BTreeMap::new(),
            next_scene_layer_id: DEFAULT_SCENE_LAYER_ID + 1,
            active_layer_id: DEFAULT_SCENE_LAYER_ID,
            selected_object_id: None,
            selected_object_ids: BTreeSet::new(),
            interaction_mode: InteractionMode::Select,
            copy_session: None,
            curve_draft: None,
            curve_drawing_mode: CurveDrawingMode::Points,
            dragging_object_id: None,
            dragging_gumball_handle: None,
            gumball_mode: GumballMode::Move,
            gumball_transform_drag: None,
            pending_drag_start: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            selection_drag: None,
            kind: PrimitiveKind::Box,
            parameters_mm: PrimitiveKind::Box.defaults(),
            profile: PolygonProfile::default(),
            profile_rectangle_mm: [10.0, 10.0],
            profile_polygon_sides: 6,
            profile_polygon_radius_mm: 5.0,
            revolve_inner_radius_mm: 3.0,
            revolve_outer_radius_mm: 5.0,
            revolve_height_mm: 5.0,
            arc: ArcFeature::default(),
            line: LineFeature::default(),
            open_polyline: OpenPolylineFeature::default(),
            extrusion_direction: [0.0, 0.0, 1.0],
            revolution_angle_deg: 360.0,
            transform: TransformParams::IDENTITY,
            material_density_g_cm3: 0.0,
            analysis: None,
            project_path: String::new(),
            recent_projects,
            project_folder,
            folder_projects,
            folder_filter: String::new(),
            viewports: [
                ViewportCameraState::for_preset(ViewPreset::Top),
                ViewportCameraState::for_preset(ViewPreset::Front),
                ViewportCameraState::for_preset(ViewPreset::Right),
                ViewportCameraState::for_preset(ViewPreset::Isometric),
            ],
            viewport_layout: ViewportLayout::Single,
            active_view: 3,
            wireframe: false,
            grid_snap_enabled: false,
            object_snaps: ObjectSnapSettings::default(),
            grid_snap_spacing_mm: 1.0,
            tessellation_linear_deflection_mm: 0.05,
            tessellation_angular_deflection_rad: 0.35,
            navigation_smooth_speed: 12.0,
            command_line: String::new(),
            command_palette_open: false,
            palette_focus_pending: false,
            new_project_confirm_open: false,
            tool_search: String::new(),
            boolean_enabled: false,
            boolean_operation: BooleanOperation::Difference,
            tool_kind: PrimitiveKind::Sphere,
            tool_parameters_mm: PrimitiveKind::Sphere.defaults(),
            tool_transform: TransformParams {
                translation_mm: [5.0, 5.0, 1.0],
                ..TransformParams::IDENTITY
            },
            array_enabled: false,
            array_mode: PatternMode::Linear,
            array_copies: 4,
            array_step_mm: [8.0, 0.0, 0.0],
            array_angle_step_deg: 45.0,
            preview_mesh: None,
            status,
            status_is_error,
        }
    }

    fn new_project(&mut self) {
        self.scene_objects.clear();
        self.next_object_id = 1;
        self.scene_layers = vec![SceneLayerData::default_layer()];
        self.layer_name_drafts.clear();
        self.next_scene_layer_id = DEFAULT_SCENE_LAYER_ID + 1;
        self.active_layer_id = DEFAULT_SCENE_LAYER_ID;
        self.copy_session = None;
        self.clear_scene_history();
        self.selection_drag = None;
        self.clear_scene_selection();
        self.interaction_mode = InteractionMode::Select;
        self.dragging_object_id = None;
        self.dragging_gumball_handle = None;
        self.gumball_transform_drag = None;
        self.reset_editor_tool();
        self.reset_view();
        self.project_path.clear();
        self.command_line.clear();
        self.page = AppPage::Editor;
        self.set_status(
            "Blank canvas. Choose a tool, then click the viewport to place it.",
            false,
        );
    }

    fn request_new_project(&mut self) {
        if self.scene_objects.is_empty() {
            self.new_project();
        } else {
            self.new_project_confirm_open = true;
        }
    }

    fn clear_scene_history(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.pending_drag_start = None;
    }

    fn sync_scene_layer_state(&mut self) {
        if !self
            .scene_layers
            .iter()
            .any(|layer| layer.id == self.active_layer_id)
        {
            self.active_layer_id = DEFAULT_SCENE_LAYER_ID;
        }
        for item in &mut self.scene_objects {
            let layer = self
                .scene_layers
                .iter()
                .find(|layer| layer.id == item.data.layer_id)
                .or_else(|| {
                    self.scene_layers
                        .iter()
                        .find(|layer| layer.id == DEFAULT_SCENE_LAYER_ID)
                });
            if let Some(layer) = layer {
                item.layer_visible = layer.visible;
                item.layer_locked = layer.locked;
                item.layer_color_rgb = layer.color_rgb;
            }
        }
    }

    fn create_scene_layer(&mut self) {
        if self.scene_layers.len() >= MAX_SCENE_LAYERS {
            self.set_status(
                format!("A project can contain at most {MAX_SCENE_LAYERS} layers."),
                true,
            );
            return;
        }
        let id = self.next_scene_layer_id;
        let Some(next_id) = id.checked_add(1) else {
            self.set_status("Layer ID space is exhausted.", true);
            return;
        };
        let mut suffix = id;
        let mut name = format!("Layer {suffix:02}");
        while self
            .scene_layers
            .iter()
            .any(|layer| layer.name.eq_ignore_ascii_case(&name))
        {
            suffix = suffix.saturating_add(1);
            name = format!("Layer {suffix:02}");
        }
        let palette = [
            [87, 176, 224],
            [191, 132, 219],
            [101, 196, 148],
            [232, 145, 110],
            [226, 194, 96],
            [106, 194, 191],
        ];
        let color_rgb = palette[(self.scene_layers.len() - 1) % palette.len()];
        self.scene_layers.push(SceneLayerData {
            id,
            name,
            color_rgb,
            visible: true,
            locked: false,
        });
        self.next_scene_layer_id = next_id.max(suffix.saturating_add(1));
        self.active_layer_id = id;
        self.set_status(
            format!(
                "Created and activated {}.",
                self.scene_layers.last().unwrap().name
            ),
            false,
        );
    }

    fn rename_scene_layer(&mut self, id: u64, name: String) {
        let name = name.trim().to_owned();
        if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
            self.set_status("Layer names must contain 1–64 printable characters.", true);
            return;
        }
        if self
            .scene_layers
            .iter()
            .any(|layer| layer.id != id && layer.name.eq_ignore_ascii_case(&name))
        {
            self.set_status("A layer already uses that name.", true);
            return;
        }
        if let Some(layer) = self.scene_layers.iter_mut().find(|layer| layer.id == id) {
            layer.name = name;
            self.layer_name_drafts.remove(&id);
            self.set_status("Layer name updated.", false);
        }
    }

    fn delete_empty_scene_layer(&mut self, id: u64) {
        if id == DEFAULT_SCENE_LAYER_ID {
            self.set_status("The Default layer cannot be deleted.", true);
            return;
        }
        let Some(index) = self.scene_layers.iter().position(|layer| layer.id == id) else {
            return;
        };
        if self
            .scene_objects
            .iter()
            .any(|item| item.data.layer_id == id)
        {
            self.set_status(
                "Move or delete this layer's objects before deleting the layer.",
                true,
            );
            return;
        }
        let layer = self.scene_layers.remove(index);
        let name = layer.name.clone();
        let was_active = self.active_layer_id == id;
        self.layer_name_drafts.remove(&id);
        if was_active {
            self.active_layer_id = DEFAULT_SCENE_LAYER_ID;
        }
        self.record_deleted_scene_layer(index, layer, was_active);
        self.set_status(format!("Deleted empty layer {name}."), false);
    }

    fn toggle_scene_layer_visibility(&mut self, id: u64) {
        if let Some(layer) = self.scene_layers.iter_mut().find(|layer| layer.id == id) {
            layer.visible = !layer.visible;
            let visible = layer.visible;
            let name = layer.name.clone();
            self.sync_scene_layer_state();
            if !visible {
                let hidden_ids: BTreeSet<_> = self
                    .scene_objects
                    .iter()
                    .filter(|item| item.data.layer_id == id)
                    .map(|item| item.data.id)
                    .collect();
                self.selected_object_ids
                    .retain(|selected| !hidden_ids.contains(selected));
                if self
                    .selected_object_id
                    .is_some_and(|selected| hidden_ids.contains(&selected))
                {
                    if let Some(next) = self.selected_object_ids.iter().next().copied() {
                        self.load_scene_item_properties(next);
                    } else {
                        self.clear_scene_selection();
                        self.reset_editor_tool();
                    }
                }
            }
            self.set_status(
                format!("{} {name}.", if visible { "Showed" } else { "Hid" }),
                false,
            );
        }
    }

    fn toggle_scene_layer_lock(&mut self, id: u64) {
        if let Some(layer) = self.scene_layers.iter_mut().find(|layer| layer.id == id) {
            layer.locked = !layer.locked;
            let name = layer.name.clone();
            let locked = layer.locked;
            self.sync_scene_layer_state();
            if locked {
                let locked_ids: BTreeSet<_> = self
                    .scene_objects
                    .iter()
                    .filter(|item| item.data.layer_id == id)
                    .map(|item| item.data.id)
                    .collect();
                self.selected_object_ids
                    .retain(|selected| !locked_ids.contains(selected));
                if self
                    .selected_object_id
                    .is_some_and(|selected| locked_ids.contains(&selected))
                {
                    if let Some(next) = self.selected_object_ids.iter().next().copied() {
                        self.load_scene_item_properties(next);
                    } else {
                        self.clear_scene_selection();
                        self.reset_editor_tool();
                    }
                }
            }
            self.set_status(
                format!("{} {name}.", if locked { "Locked" } else { "Unlocked" }),
                false,
            );
        }
    }

    fn assign_selection_to_active_layer(&mut self) {
        let Some(layer) = self
            .scene_layers
            .iter()
            .find(|layer| layer.id == self.active_layer_id)
        else {
            self.set_status("Choose an existing layer first.", true);
            return;
        };
        if !layer.visible || layer.locked {
            self.set_status(
                "The active layer must be visible and unlocked for assignment.",
                true,
            );
            return;
        }
        let layer_name = layer.name.clone();
        let changes: Vec<_> = self
            .scene_objects
            .iter()
            .filter(|item| {
                self.selected_object_ids.contains(&item.data.id)
                    && item.is_selectable()
                    && item.data.layer_id != self.active_layer_id
            })
            .map(|item| (item.data.id, item.data.layer_id, self.active_layer_id))
            .collect();
        if changes.is_empty() {
            self.set_status(
                "Select unlocked objects from another layer to assign them.",
                false,
            );
            return;
        }
        SceneEdit::ChangeLayers {
            changes: changes.clone(),
        }
        .apply(&mut self.scene_objects, true);
        self.record_scene_edit(SceneEdit::ChangeLayers { changes });
        self.sync_scene_layer_state();
        self.set_status(
            format!(
                "Assigned {} object(s) to {}.",
                self.selected_object_ids
                    .iter()
                    .filter(
                        |id| self.scene_objects.iter().any(|item| item.data.id == **id
                            && item.is_selectable()
                            && item.data.layer_id == self.active_layer_id)
                    )
                    .count(),
                layer_name
            ),
            false,
        );
    }

    fn select_objects_on_layer(&mut self, layer_id: u64) {
        let Some(layer) = self.scene_layers.iter().find(|layer| layer.id == layer_id) else {
            return;
        };
        let layer_name = layer.name.clone();
        let selected_ids: BTreeSet<_> = self
            .scene_objects
            .iter()
            .filter(|item| item.data.layer_id == layer_id && item.is_selectable())
            .map(|item| item.data.id)
            .collect();
        let selected = expand_scene_selection_to_groups(&self.scene_objects, &selected_ids);
        if selected.is_empty() {
            self.set_status(format!("No selectable objects on {layer_name}."), false);
            return;
        }
        self.selected_object_ids = selected;
        if let Some(id) = self.selected_object_ids.iter().next().copied() {
            self.load_scene_item_properties(id);
        }
        self.set_status(
            format!(
                "Selected {} object(s) on {layer_name}.",
                self.selected_object_ids.len()
            ),
            false,
        );
    }

    fn select_objects_by_type(&mut self) {
        self.select_matching_objects(false);
    }

    fn select_similar_objects(&mut self) {
        self.select_matching_objects(true);
    }

    fn select_matching_objects(&mut self, compare_feature_settings: bool) {
        let Some(anchor_id) = self.selected_object_id else {
            self.set_status("Select an object first.", false);
            return;
        };
        let Some(anchor) = self
            .scene_objects
            .iter()
            .find(|item| item.data.id == anchor_id)
        else {
            self.clear_scene_selection();
            self.set_status("The selected object no longer exists.", true);
            return;
        };
        if !anchor.is_selectable() {
            self.set_status("The selected object is hidden or locked.", false);
            return;
        }
        let anchor_model = anchor.data.model;
        let selected_ids: BTreeSet<_> = self
            .scene_objects
            .iter()
            .filter(|item| item.is_selectable())
            .filter(|item| {
                if compare_feature_settings {
                    models_are_similar(anchor_model, item.data.model)
                } else {
                    item.data.model.kind == anchor_model.kind
                }
            })
            .map(|item| item.data.id)
            .collect();
        self.selected_object_ids =
            expand_scene_selection_to_groups(&self.scene_objects, &selected_ids);
        self.load_scene_item_properties(anchor_id);
        let description = if compare_feature_settings {
            "similar objects"
        } else {
            "objects of this type"
        };
        self.set_status(
            format!("Selected {} {description}.", self.selected_object_ids.len()),
            false,
        );
    }

    fn hide_selected_scene_objects(&mut self) {
        let changes = self
            .scene_objects
            .iter()
            .filter(|item| self.selected_object_ids.contains(&item.data.id) && item.is_selectable())
            .map(|item| (item.data.id, item.data.visible, false))
            .collect();
        self.apply_object_visibility_changes(changes, "Hid");
    }

    fn show_all_hidden_scene_objects(&mut self) {
        let changes = self
            .scene_objects
            .iter()
            .filter(|item| !item.data.visible)
            .map(|item| (item.data.id, false, true))
            .collect();
        self.apply_object_visibility_changes(changes, "Showed");
    }

    fn set_scene_object_visibility(&mut self, id: u64, visible: bool) {
        let Some(item) = self.scene_objects.iter().find(|item| item.data.id == id) else {
            return;
        };
        let was_visible = item.data.visible;
        if was_visible == visible {
            return;
        }
        self.apply_object_visibility_changes(
            vec![(id, was_visible, visible)],
            if visible { "Showed" } else { "Hid" },
        );
    }

    fn set_scene_object_locked(&mut self, id: u64, locked: bool) {
        let Some(item) = self.scene_objects.iter().find(|item| item.data.id == id) else {
            return;
        };
        let was_locked = item.data.locked;
        if was_locked == locked {
            return;
        }
        if locked {
            let invalidates_copy = self
                .copy_session
                .as_ref()
                .is_some_and(|session| session.source_objects.iter().any(|source| source.id == id));
            if invalidates_copy {
                self.finish_interactive_copy();
            }
            self.cancel_gumball_transform();
            self.selection_drag = None;
        }
        let edit = SceneEdit::SetObjectLock {
            changes: vec![(id, was_locked, locked)],
        };
        edit.apply(&mut self.scene_objects, true);
        self.record_scene_edit(edit);
        self.refresh_editor_after_history();
        self.set_status(
            format!(
                "{} object {id}.",
                if locked { "Locked" } else { "Unlocked" }
            ),
            false,
        );
    }

    fn rename_scene_object(&mut self, id: u64, name: String) {
        let candidate = match SceneObjectName::new(&name) {
            Ok(name) => name,
            Err(error) => {
                self.object_name_drafts.insert(
                    id,
                    self.scene_objects
                        .iter()
                        .find(|item| item.data.id == id)
                        .map(|item| item.data.name.as_str().to_owned())
                        .unwrap_or_default(),
                );
                self.set_status(format!("Could not rename object: {error}"), true);
                return;
            }
        };
        let Some(item) = self.scene_objects.iter().find(|item| item.data.id == id) else {
            return;
        };
        if item.data.name == candidate {
            self.object_name_drafts
                .insert(id, candidate.as_str().to_owned());
            return;
        }
        let before = item.data.name;
        let edit = SceneEdit::RenameObjects {
            changes: vec![(id, before, candidate)],
        };
        edit.apply(&mut self.scene_objects, true);
        self.record_scene_edit(edit);
        self.object_name_drafts
            .insert(id, candidate.as_str().to_owned());
        self.refresh_editor_after_history();
        self.set_status(
            format!("Renamed object {id} to {}.", candidate.as_str()),
            false,
        );
    }

    fn group_selected_scene_objects(&mut self) {
        let selected: Vec<_> = self
            .scene_objects
            .iter()
            .filter(|item| self.selected_object_ids.contains(&item.data.id) && item.is_selectable())
            .collect();
        if selected.len() < 2 {
            self.set_status("Select at least two objects to group.", false);
            return;
        }
        if selected.iter().any(|item| item.data.group_id.is_some()) {
            self.set_status(
                "Ungroup selected objects before creating a new group.",
                false,
            );
            return;
        }
        let group_id = self.next_group_id;
        let Some(next_group_id) = group_id.checked_add(1) else {
            self.set_status("The scene group ID space is exhausted.", true);
            return;
        };
        let changes = selected
            .iter()
            .map(|item| (item.data.id, None, Some(group_id)))
            .collect::<Vec<_>>();
        let count = changes.len();
        let edit = SceneEdit::SetGroup { changes };
        edit.apply(&mut self.scene_objects, true);
        self.record_scene_edit(edit);
        self.next_group_id = next_group_id;
        self.refresh_editor_after_history();
        self.set_status(
            format!("Grouped {count} objects as Group {group_id}."),
            false,
        );
    }

    fn ungroup_selected_scene_objects(&mut self) {
        let selected_group_ids: BTreeSet<_> = self
            .scene_objects
            .iter()
            .filter(|item| self.selected_object_ids.contains(&item.data.id) && item.is_selectable())
            .filter_map(|item| item.data.group_id)
            .collect();
        if selected_group_ids.is_empty() {
            self.set_status("Select a grouped object to ungroup it.", false);
            return;
        }
        let changes: Vec<_> = self
            .scene_objects
            .iter()
            .filter_map(|item| {
                item.data
                    .group_id
                    .filter(|group_id| selected_group_ids.contains(group_id))
                    .map(|group_id| (item.data.id, Some(group_id), None))
            })
            .collect();
        let count = changes.len();
        let edit = SceneEdit::SetGroup { changes };
        edit.apply(&mut self.scene_objects, true);
        self.record_scene_edit(edit);
        self.refresh_editor_after_history();
        self.set_status(format!("Ungrouped {count} objects."), false);
    }

    fn apply_object_visibility_changes(&mut self, changes: Vec<(u64, bool, bool)>, verb: &str) {
        if changes.is_empty() {
            self.set_status("No object visibility changes to apply.", false);
            return;
        }
        let count = changes.len();
        let edit = SceneEdit::SetVisibility { changes };
        edit.apply(&mut self.scene_objects, true);
        self.record_scene_edit(edit);
        self.refresh_editor_after_history();
        self.set_status(format!("{verb} {count} object(s)."), false);
    }

    fn record_scene_edit(&mut self, edit: SceneEdit) {
        self.undo_stack.push(SceneHistoryEdit::Objects(edit));
        if self.undo_stack.len() > MAX_SCENE_HISTORY_STEPS {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    fn record_deleted_scene_layer(
        &mut self,
        index: usize,
        layer: SceneLayerData,
        was_active: bool,
    ) {
        self.undo_stack.push(SceneHistoryEdit::DeleteLayer {
            index,
            layer,
            was_active,
        });
        if self.undo_stack.len() > MAX_SCENE_HISTORY_STEPS {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    fn apply_scene_history_edit(&mut self, edit: &SceneHistoryEdit, forward: bool) {
        match edit {
            SceneHistoryEdit::Objects(edit) => edit.apply(&mut self.scene_objects, forward),
            SceneHistoryEdit::DeleteLayer {
                index,
                layer,
                was_active,
            } => {
                if forward {
                    if let Some(current_index) = self
                        .scene_layers
                        .iter()
                        .position(|current| current.id == layer.id)
                    {
                        self.scene_layers.remove(current_index);
                    }
                    if self.active_layer_id == layer.id {
                        self.active_layer_id = DEFAULT_SCENE_LAYER_ID;
                    }
                } else if !self
                    .scene_layers
                    .iter()
                    .any(|current| current.id == layer.id)
                {
                    self.scene_layers
                        .insert((*index).min(self.scene_layers.len()), layer.clone());
                    if *was_active && self.active_layer_id == DEFAULT_SCENE_LAYER_ID {
                        self.active_layer_id = layer.id;
                    }
                }
            }
        }
    }

    fn start_scene_drag(&mut self) {
        self.pending_drag_start = Some(
            self.scene_objects
                .iter()
                .filter(|item| {
                    self.selected_object_ids.contains(&item.data.id) && item.is_selectable()
                })
                .map(|item| (item.data.id, item.data.model.transform.translation_mm))
                .collect(),
        );
    }

    fn finish_scene_drag(&mut self) {
        let Some(before) = self.pending_drag_start.take() else {
            return;
        };
        let deltas: Vec<_> = before
            .into_iter()
            .filter_map(|(id, old_translation)| {
                let item = self.scene_objects.iter().find(|item| item.data.id == id)?;
                let delta = std::array::from_fn(|axis| {
                    let model_delta =
                        item.data.model.transform.translation_mm[axis] - old_translation[axis];
                    if item.data.model.transform.mirror_axes[axis] {
                        -model_delta
                    } else {
                        model_delta
                    }
                });
                delta
                    .iter()
                    .any(|amount| amount.abs() > f64::EPSILON)
                    .then_some((id, delta))
            })
            .collect();
        if !deltas.is_empty() {
            let count = deltas.len();
            self.record_scene_edit(SceneEdit::Move { deltas });
            self.set_status(format!("Moved {count} selected object(s)."), false);
        }
    }

    fn record_scene_translation(&mut self, ids: &BTreeSet<u64>, delta_mm: [f64; 3]) {
        if delta_mm.iter().all(|amount| amount.abs() <= f64::EPSILON) {
            return;
        }
        let deltas: Vec<_> = ids
            .iter()
            .filter(|id| {
                self.scene_objects
                    .iter()
                    .any(|item| item.data.id == **id && item.is_selectable())
            })
            .map(|id| (*id, delta_mm))
            .collect();
        if !deltas.is_empty() {
            self.record_scene_edit(SceneEdit::Move { deltas });
        }
    }

    fn refresh_editor_after_history(&mut self) {
        self.sync_scene_layer_state();
        self.object_name_drafts
            .retain(|id, _| self.scene_objects.iter().any(|item| item.data.id == *id));
        for item in &self.scene_objects {
            self.object_name_drafts
                .insert(item.data.id, item.data.name.as_str().to_owned());
        }
        self.selected_object_ids.retain(|id| {
            self.scene_objects
                .iter()
                .any(|item| item.data.id == *id && item.is_selectable())
        });
        if self
            .selected_object_id
            .is_some_and(|id| self.selected_object_ids.contains(&id))
        {
            if let Some(id) = self.selected_object_id {
                self.load_scene_item_properties(id);
            }
        } else if let Some(id) = self.selected_object_ids.iter().next().copied() {
            self.load_scene_item_properties(id);
        } else {
            self.selected_object_id = None;
            self.analysis = None;
            self.preview_mesh = None;
        }
    }

    fn undo_scene_edit(&mut self) {
        let Some(edit) = self.undo_stack.pop() else {
            self.set_status("Nothing to undo.", false);
            return;
        };
        let was_layer_edit = matches!(&edit, SceneHistoryEdit::DeleteLayer { .. });
        self.apply_scene_history_edit(&edit, false);
        self.redo_stack.push(edit);
        self.refresh_editor_after_history();
        self.set_status(
            if was_layer_edit {
                "Undo · restored deleted layer."
            } else {
                "Undo · scene edit restored."
            },
            false,
        );
    }

    fn redo_scene_edit(&mut self) {
        let Some(edit) = self.redo_stack.pop() else {
            self.set_status("Nothing to redo.", false);
            return;
        };
        let was_layer_edit = matches!(&edit, SceneHistoryEdit::DeleteLayer { .. });
        self.apply_scene_history_edit(&edit, true);
        self.undo_stack.push(edit);
        self.refresh_editor_after_history();
        self.set_status(
            if was_layer_edit {
                "Redo · deleted layer again."
            } else {
                "Redo · scene edit applied."
            },
            false,
        );
    }

    fn open_project(&mut self) {
        let Some(path) = FileDialog::new()
            .add_filter("Open Jewel CAD project", &["ojcad"])
            .pick_file()
        else {
            return;
        };
        self.open_project_path(path);
    }

    fn open_project_path(&mut self, path: PathBuf) {
        match load_scene(&path) {
            Ok(document) => {
                self.scene_layers = document.layers;
                self.layer_name_drafts.clear();
                self.object_name_drafts.clear();
                self.next_scene_layer_id = document.next_layer_id;
                self.active_layer_id = document.active_layer_id;
                self.next_group_id = document.next_group_id;
                self.scene_objects = document
                    .objects
                    .into_iter()
                    .map(scene_item_from_model)
                    .collect();
                self.sync_scene_layer_state();
                self.clear_scene_history();
                self.selection_drag = None;
                self.next_object_id = document.next_object_id;
                self.copy_session = None;
                self.clear_scene_selection();
                self.interaction_mode = InteractionMode::Select;
                self.dragging_object_id = None;
                self.dragging_gumball_handle = None;
                self.gumball_transform_drag = None;
                if let Some(id) = self
                    .scene_objects
                    .iter()
                    .find(|item| item.is_selectable())
                    .map(|item| item.data.id)
                {
                    self.load_scene_item_into_editor(id);
                } else {
                    self.reset_editor_tool();
                }
                self.reset_view();
                self.project_path = path.to_string_lossy().into_owned();
                self.page = AppPage::Editor;
                match self.record_recent_project(path) {
                    Ok(()) => self.set_status(
                        format!("Project loaded · {} object(s)", self.scene_objects.len()),
                        false,
                    ),
                    Err(error) => self.set_status(
                        format!("Project loaded; recent list could not be saved: {error}"),
                        true,
                    ),
                }
            }
            Err(error) => self.set_status(format!("Could not open project: {error}"), true),
        }
    }

    fn create_project_dialog(&mut self) {
        let Some(mut path) = FileDialog::new()
            .add_filter("Open Jewel CAD project", &["ojcad"])
            .set_file_name("jewelry_design.ojcad")
            .save_file()
        else {
            return;
        };
        if path.extension().is_none() {
            path.set_extension("ojcad");
        }
        let document = SceneDocument::new();
        match save_scene(&path, &document) {
            Ok(()) => {
                self.scene_objects.clear();
                self.object_name_drafts.clear();
                self.next_object_id = 1;
                self.next_group_id = document.next_group_id;
                self.scene_layers = document.layers.clone();
                self.layer_name_drafts.clear();
                self.next_scene_layer_id = document.next_layer_id;
                self.active_layer_id = document.active_layer_id;
                self.clear_scene_history();
                self.selection_drag = None;
                self.copy_session = None;
                self.clear_scene_selection();
                self.interaction_mode = InteractionMode::Select;
                self.dragging_object_id = None;
                self.dragging_gumball_handle = None;
                self.gumball_transform_drag = None;
                self.reset_editor_tool();
                self.reset_view();
                self.project_path = path.to_string_lossy().into_owned();
                self.page = AppPage::Editor;
                match self.record_recent_project(path) {
                    Ok(()) => self.set_status(
                        "Empty project created. Choose a tool, then click the viewport to place it.",
                        false,
                    ),
                    Err(error) => self.set_status(
                        format!("Project created; recent list could not be saved: {error}"),
                        true,
                    ),
                }
            }
            Err(error) => self.set_status(format!("Could not create project: {error}"), true),
        }
    }

    fn record_recent_project(&mut self, path: PathBuf) -> io::Result<()> {
        self.recent_projects
            .retain(|recent| !same_path(recent, &path));
        self.recent_projects.insert(0, path);
        self.recent_projects.truncate(MAX_RECENT_PROJECTS);
        store_recent_projects(&self.recent_projects)
    }

    fn remove_recent_project(&mut self, path: &Path) {
        self.recent_projects
            .retain(|recent| !same_path(recent, path));
        if let Err(error) = store_recent_projects(&self.recent_projects) {
            self.set_status(format!("Could not update recent projects: {error}"), true);
        }
    }

    fn choose_project_folder(&mut self) {
        let mut dialog = FileDialog::new();
        if let Some(folder) = &self.project_folder {
            dialog = dialog.set_directory(folder);
        }
        if let Some(folder) = dialog.pick_folder() {
            self.set_project_folder(folder);
        }
    }

    fn set_project_folder(&mut self, folder: PathBuf) {
        match scan_project_folder(&folder) {
            Ok(projects) => {
                self.project_folder = Some(folder);
                self.folder_projects = projects;
                self.set_status("Folder loaded. Choose a project to open it.", false);
            }
            Err(error) => self.set_status(format!("Could not read project folder: {error}"), true),
        }
    }

    fn refresh_project_folder(&mut self) {
        if let Some(folder) = self.project_folder.clone() {
            self.set_project_folder(folder);
        }
    }

    fn save_project(&mut self) -> bool {
        let path = self.project_path.trim();
        if path.is_empty() {
            return self.save_project_as();
        }
        self.write_project(PathBuf::from(path))
    }

    fn save_project_as(&mut self) -> bool {
        let Some(mut path) = FileDialog::new()
            .add_filter("Open Jewel CAD project", &["ojcad"])
            .set_file_name("jewelry_box.ojcad")
            .save_file()
        else {
            return false;
        };
        if path.extension().is_none() {
            path.set_extension("ojcad");
        }
        self.project_path = path.to_string_lossy().into_owned();
        self.write_project(path)
    }

    fn export_current_mesh(&mut self, format: MeshExportFormat) {
        let (label, extension, filter) = match format {
            MeshExportFormat::BinaryStl => ("STL", "stl", "STL mesh"),
            MeshExportFormat::Obj => ("OBJ", "obj", "OBJ mesh"),
        };
        let stem = if self.project_path.is_empty() {
            "open_jewel_model".to_owned()
        } else {
            Path::new(&self.project_path)
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        };
        let Some(mut path) = FileDialog::new()
            .add_filter(filter, &[extension])
            .set_file_name(format!("{stem}.{extension}"))
            .save_file()
        else {
            return;
        };
        if path.extension().is_none() {
            path.set_extension(extension);
        }
        let model = self
            .selected_object_id
            .and_then(|id| {
                self.scene_objects
                    .iter()
                    .find(|item| item.data.id == id)
                    .map(|item| item.data.model)
            })
            .or_else(|| (self.scene_objects.len() == 1).then(|| self.scene_objects[0].data.model));
        let result = model
            .map(Ok)
            .unwrap_or_else(|| self.current_model())
            .and_then(|model| export_model(model, &path, format));
        match result {
            Ok(summary) => self.set_status(
                format!(
                    "Exported {label} · {} triangles · millimetres · 0.05 mm linear deflection",
                    summary.triangles
                ),
                false,
            ),
            Err(error) => self.set_status(format!("Could not export mesh: {error}"), true),
        }
    }

    fn scene_document_for_save(&mut self) -> Result<SceneDocument, Box<dyn Error>> {
        if let Some(id) = self.selected_object_id {
            let index = self
                .scene_objects
                .iter()
                .position(|item| item.data.id == id)
                .ok_or("selected object no longer exists")?;
            let before = self.scene_objects[index].data;
            if !self.scene_objects[index].layer_locked && !before.locked {
                let model = self.current_model()?;
                let mut after = SceneObjectData::in_layer(id, model, before.layer_id);
                after.visible = before.visible;
                after.locked = before.locked;
                after.name = before.name;
                after.group_id = before.group_id;
                if before != after {
                    self.record_scene_edit(SceneEdit::Replace { before, after });
                    self.scene_objects[index].data = after;
                }
            }
        }
        Ok(SceneDocument {
            next_object_id: self.next_object_id,
            objects: self.scene_objects.iter().map(|item| item.data).collect(),
            next_group_id: self.next_group_id,
            next_layer_id: self.next_scene_layer_id,
            active_layer_id: self.active_layer_id,
            layers: self.scene_layers.clone(),
        })
    }

    fn write_project(&mut self, path: PathBuf) -> bool {
        let result = self
            .scene_document_for_save()
            .and_then(|document| save_scene(&path, &document));
        let saved = result.is_ok();
        match result {
            Ok(()) => {
                self.project_path = path.to_string_lossy().into_owned();
                match self.record_recent_project(path.clone()) {
                    Ok(()) => {
                        self.set_status(format!("Saved project to {}", path.display()), false)
                    }
                    Err(error) => self.set_status(
                        format!("Saved project; recent list could not be saved: {error}"),
                        true,
                    ),
                }
            }
            Err(error) => self.set_status(format!("Could not save project: {error}"), true),
        }
        saved
    }

    fn regenerate(&mut self) {
        if self.selected_object_id.is_some_and(|id| {
            self.scene_objects
                .iter()
                .any(|item| item.data.id == id && (item.layer_locked || item.data.locked))
        }) {
            self.set_status(
                "Unlock this object and its layer before editing its geometry.",
                true,
            );
            return;
        }
        let result = self.current_model().and_then(|model| {
            build_scene_item(
                SceneObjectData::in_layer(0, model, self.active_layer_id),
                self.tessellation_linear_deflection_mm,
                self.tessellation_angular_deflection_rad,
            )
        });

        match result {
            Ok(item) => {
                let Some(analysis) = item.analysis else {
                    self.set_status("OCCT did not provide regenerated geometry.", true);
                    return;
                };
                if let Some(id) = self.selected_object_id {
                    if let Some(index) = self
                        .scene_objects
                        .iter()
                        .position(|existing| existing.data.id == id)
                    {
                        let before = self.scene_objects[index].data;
                        let after = SceneObjectData {
                            id,
                            model: item.data.model,
                            layer_id: before.layer_id,
                            visible: before.visible,
                            locked: before.locked,
                            name: before.name,
                            group_id: before.group_id,
                        };
                        if before != after {
                            self.record_scene_edit(SceneEdit::Replace { before, after });
                            self.scene_objects[index] = SceneItem {
                                data: after,
                                mesh: item.mesh.clone(),
                                analysis: Some(analysis),
                                layer_visible: item.layer_visible,
                                layer_locked: item.layer_locked,
                                layer_color_rgb: item.layer_color_rgb,
                            };
                        }
                    }
                }
                self.sync_scene_layer_state();
                self.analysis = Some(analysis);
                self.preview_mesh = Some(item.mesh);
                let dimensions = analysis.bounds_mm;
                let feature_summary = match self.kind {
                    PrimitiveKind::LineCurve => {
                        format!("Open line · length {:.3} mm", analysis.length_mm)
                    }
                    PrimitiveKind::OpenPolylineCurve => {
                        format!("Open polyline · length {:.3} mm", analysis.length_mm)
                    }
                    PrimitiveKind::ArcCurve => {
                        format!("Open arc · length {:.3} mm", analysis.length_mm)
                    }
                    kind if kind.is_curve() => {
                        format!("Closed curve · length {:.3} mm", analysis.length_mm)
                    }
                    kind if kind.is_surface() => {
                        format!("Surface · area {:.3} mm²", analysis.surface_area_mm2)
                    }
                    _ => format!("Solid · volume {:.3} mm³", analysis.volume_mm3),
                };
                self.set_status(
                    format!(
                        "{} · {} · bounds {:.3} × {:.3} × {:.3} mm",
                        if analysis.valid { "Valid" } else { "Invalid" },
                        feature_summary,
                        dimensions[3] - dimensions[0],
                        dimensions[4] - dimensions[1],
                        dimensions[5] - dimensions[2],
                    ),
                    !analysis.valid,
                );
            }
            Err(error) => self.set_status(format!("Could not regenerate shape: {error}"), true),
        }
    }

    fn current_model(&self) -> Result<PrimitiveModel, Box<dyn Error>> {
        let mut model = PrimitiveModel::new(self.kind, self.parameters_mm)?
            .with_transform(self.transform)?
            .with_profile(self.profile)?
            .with_arc(self.kind.uses_arc().then_some(self.arc))?
            .with_line(self.kind.uses_line().then_some(self.line))?
            .with_open_polyline(self.kind.uses_open_polyline().then_some(self.open_polyline))?
            .with_extrusion_direction_if_supported(self.extrusion_direction)?
            .with_revolution_angle_if_supported(self.revolution_angle_deg)?
            .with_material_density(
                (self.material_density_g_cm3 > 0.0).then_some(self.material_density_g_cm3),
            )?;
        if self.boolean_enabled {
            let boolean = BooleanFeature::new(
                self.boolean_operation,
                self.tool_kind,
                self.tool_parameters_mm,
                self.tool_transform,
            )?;
            model = model.with_boolean(Some(boolean));
        }
        if self.array_enabled {
            let pattern = match self.array_mode {
                PatternMode::Linear => {
                    PatternFeature::linear(self.array_copies, self.array_step_mm)?
                }
                PatternMode::PolarZ => {
                    PatternFeature::polar_z(self.array_copies, self.array_angle_step_deg)?
                }
            };
            model = model.with_pattern(Some(pattern));
        }
        Ok(model)
    }

    fn reset_editor_tool(&mut self) {
        self.curve_draft = None;
        self.curve_drawing_mode = CurveDrawingMode::Points;
        self.kind = PrimitiveKind::Box;
        self.parameters_mm = self.kind.defaults();
        self.profile = PolygonProfile::default();
        self.arc = ArcFeature::default();
        self.line = LineFeature::default();
        self.open_polyline = OpenPolylineFeature::default();
        self.profile_rectangle_mm = [10.0, 10.0];
        self.profile_polygon_sides = 6;
        self.profile_polygon_radius_mm = 5.0;
        self.revolve_inner_radius_mm = 3.0;
        self.revolve_outer_radius_mm = 5.0;
        self.revolve_height_mm = 5.0;
        self.extrusion_direction = [0.0, 0.0, 1.0];
        self.revolution_angle_deg = 360.0;
        self.transform = TransformParams::IDENTITY;
        self.material_density_g_cm3 = 0.0;
        self.boolean_enabled = false;
        self.boolean_operation = BooleanOperation::Difference;
        self.tool_kind = PrimitiveKind::Sphere;
        self.tool_parameters_mm = self.tool_kind.defaults();
        self.tool_transform = TransformParams {
            translation_mm: [5.0, 5.0, 1.0],
            ..TransformParams::IDENTITY
        };
        self.array_enabled = false;
        self.array_mode = PatternMode::Linear;
        self.array_copies = 4;
        self.array_step_mm = [8.0, 0.0, 0.0];
        self.array_angle_step_deg = 45.0;
        self.analysis = None;
        self.preview_mesh = None;
    }

    fn load_scene_item_into_editor(&mut self, id: u64) {
        let Some(item) = self
            .scene_objects
            .iter()
            .find(|item| item.data.id == id && item.is_selectable())
        else {
            return;
        };
        let group_id = item.data.group_id;
        self.selected_object_ids =
            expand_scene_selection_to_groups(&self.scene_objects, &BTreeSet::from([id]));
        if group_id.is_none() {
            self.selected_object_ids.clear();
            self.selected_object_ids.insert(id);
        }
        self.load_scene_item_properties(id);
    }

    fn load_scene_item_properties(&mut self, id: u64) {
        let Some((data, mesh, analysis)) = self
            .scene_objects
            .iter()
            .find(|item| item.data.id == id)
            .map(|item| (item.data, item.mesh.clone(), item.analysis))
        else {
            return;
        };
        let model = data.model;
        self.copy_session = None;
        self.curve_draft = None;
        self.selected_object_id = Some(id);
        self.interaction_mode = InteractionMode::Select;
        self.dragging_object_id = None;
        self.dragging_gumball_handle = None;
        self.gumball_transform_drag = None;
        self.kind = model.kind;
        self.curve_drawing_mode = CurveDrawingMode::Points;
        self.parameters_mm = model.values();
        self.profile = model.profile;
        self.arc = model.arc.unwrap_or_default();
        self.line = model.line.unwrap_or_default();
        self.open_polyline = model.open_polyline.unwrap_or_default();
        self.extrusion_direction = model.extrusion_direction;
        self.revolution_angle_deg = model.revolution_angle_deg;
        self.transform = model.transform;
        self.material_density_g_cm3 = model.material_density_g_cm3.unwrap_or(0.0);
        self.boolean_enabled = model.boolean.is_some();
        if let Some(boolean) = model.boolean {
            self.boolean_operation = boolean.operation;
            self.tool_kind = boolean.tool_kind;
            self.tool_parameters_mm = boolean.values_mm();
            self.tool_transform = boolean.tool_transform;
        }
        self.array_enabled = model.pattern.is_some();
        if let Some(pattern) = model.pattern {
            self.array_mode = pattern.mode;
            self.array_copies = pattern.copies;
            self.array_step_mm = pattern.step_mm;
            self.array_angle_step_deg = pattern.angle_step_deg;
        }
        self.analysis = analysis;
        self.preview_mesh = Some(mesh);
        self.set_status(
            format!("Selected {} {id}", model.kind.display_name()),
            false,
        );
    }

    fn clear_scene_selection(&mut self) {
        self.selected_object_id = None;
        self.selected_object_ids.clear();
    }

    fn toggle_scene_selection(&mut self, id: u64) {
        let Some(item) = self
            .scene_objects
            .iter()
            .find(|item| item.data.id == id && item.is_selectable())
        else {
            return;
        };
        let group_id = item.data.group_id;
        let member_ids = if let Some(group_id) = group_id {
            self.scene_objects
                .iter()
                .filter(|item| item.is_selectable() && item.data.group_id == Some(group_id))
                .map(|item| item.data.id)
                .collect::<BTreeSet<_>>()
        } else {
            BTreeSet::from([id])
        };
        if member_ids
            .iter()
            .all(|member_id| self.selected_object_ids.contains(member_id))
        {
            self.selected_object_ids
                .retain(|selected| !member_ids.contains(selected));
            if self
                .selected_object_id
                .is_some_and(|active| member_ids.contains(&active))
            {
                if let Some(next_id) = self.selected_object_ids.iter().next().copied() {
                    self.load_scene_item_properties(next_id);
                } else {
                    self.clear_scene_selection();
                    self.reset_editor_tool();
                    self.set_status("Selection cleared", false);
                }
            } else {
                self.set_status(
                    format!("Removed {} object(s) from selection", member_ids.len()),
                    false,
                );
            }
        } else {
            self.selected_object_ids.extend(member_ids.iter().copied());
            self.load_scene_item_properties(id);
            self.set_status(
                format!("Selected {} objects", self.selected_object_ids.len()),
                false,
            );
        }
    }

    fn place_current_tool_at(&mut self, position_mm: [f64; 3]) {
        let result = (|| {
            let mut model = self.current_model()?;
            let mut transform = model.transform;
            for (axis, value) in position_mm.into_iter().enumerate() {
                transform.translation_mm[axis] += value;
            }
            model = model.with_transform(transform)?;
            let placed_name = model.kind.display_name();
            self.add_scene_model(model)?;
            Ok::<_, Box<dyn Error>>(placed_name)
        })();

        match result {
            Ok(placed_name) => self.set_status(
                format!("Placed {placed_name} · click to place another · Esc to select"),
                false,
            ),
            Err(error) => self.set_status(format!("Could not place object: {error}"), true),
        }
    }

    fn add_scene_model(&mut self, model: PrimitiveModel) -> Result<u64, Box<dyn Error>> {
        if self.scene_objects.len() >= super::MAX_SCENE_OBJECTS {
            return Err(format!(
                "a project can contain at most {} objects",
                super::MAX_SCENE_OBJECTS
            )
            .into());
        }
        let layer = self
            .scene_layers
            .iter()
            .find(|layer| layer.id == self.active_layer_id)
            .ok_or("active layer no longer exists")?;
        if !layer.visible || layer.locked {
            return Err("the active layer must be visible and unlocked to create objects".into());
        }
        let id = self.next_object_id;
        let next_id = id
            .checked_add(1)
            .ok_or("scene object ID space is exhausted")?;
        let object = SceneObjectData::in_layer(id, model, self.active_layer_id);
        let index = self.scene_objects.len();
        let item = scene_item_from_model(object);
        self.record_scene_edit(SceneEdit::Add { index, object });
        self.scene_objects.push(item);
        self.sync_scene_layer_state();
        self.next_object_id = next_id;
        self.clear_scene_selection();
        self.analysis = None;
        self.preview_mesh = None;
        self.interaction_mode = InteractionMode::Place;
        Ok(id)
    }

    fn handle_tool_viewport_click(
        &mut self,
        point_mm: [f64; 3],
        camera: SceneCamera,
        view_index: usize,
    ) {
        match self.kind {
            PrimitiveKind::LineCurve
            | PrimitiveKind::OpenPolylineCurve
            | PrimitiveKind::PolylineCurve
            | PrimitiveKind::CircleCurve
            | PrimitiveKind::EllipseCurve
            | PrimitiveKind::ArcCurve => {
                self.add_curve_draft_point(point_mm, camera, view_index);
            }
            _ => self.place_current_tool_at(point_mm),
        }
    }

    fn add_curve_draft_point(
        &mut self,
        point_mm: [f64; 3],
        camera: SceneCamera,
        view_index: usize,
    ) {
        if point_mm
            .iter()
            .any(|coordinate| !coordinate.is_finite() || coordinate.abs() > 1e7)
        {
            self.set_status(
                "Curve points must be finite and within ±10,000,000 mm.",
                true,
            );
            return;
        }
        if let Some(draft) = &self.curve_draft {
            if draft.view_index != view_index {
                self.set_status(
                    "Continue this curve in the viewport where its first point was set, or cancel it.",
                    true,
                );
                return;
            }
        } else {
            let (plane_right, plane_up) = camera.construction_plane_basis();
            self.curve_draft = Some(CurveDraft {
                kind: self.kind,
                drawing_mode: self.curve_drawing_mode,
                view_index,
                plane_right,
                plane_up,
                points_mm: vec![point_mm],
            });
            self.set_status(
                if self.curve_drawing_mode == CurveDrawingMode::Rectangle {
                    "Rectangle first corner set · click the opposite corner."
                } else {
                    match self.kind {
                    PrimitiveKind::LineCurve => "Line start set · click the endpoint.",
                    PrimitiveKind::OpenPolylineCurve => {
                        "Polyline start set · click vertices, then Finish curve or double-click."
                    }
                    PrimitiveKind::PolylineCurve => {
                        "Profile start set · add at least three vertices, then Finish curve."
                    }
                    PrimitiveKind::CircleCurve => "Circle center set · click the circumference.",
                    PrimitiveKind::EllipseCurve => {
                        "Ellipse center set · click the major-axis endpoint."
                    }
                    PrimitiveKind::ArcCurve => "Arc center set · click the start point.",
                    _ => unreachable!(),
                    }
                },
                false,
            );
            return;
        }

        let draft = self.curve_draft.as_mut().expect("draft was created above");
        let point_mm = draft.project_to_plane(point_mm);
        let previous = *draft.points_mm.last().expect("draft has a starting point");
        if point_mm
            .iter()
            .zip(previous)
            .map(|(point, previous)| (point - previous).powi(2))
            .sum::<f64>()
            <= 1e-16
        {
            self.set_status(
                "That point matches the previous vertex; click a different point.",
                true,
            );
            return;
        }
        if draft.kind == PrimitiveKind::EllipseCurve && draft.points_mm.len() >= 3 {
            self.set_status(
                "Remove the invalid minor-axis point with Ctrl+Z before trying again.",
                true,
            );
            return;
        }
        if draft.kind == PrimitiveKind::ArcCurve && draft.points_mm.len() >= 3 {
            self.set_status(
                "Remove the invalid arc endpoint with Ctrl+Z before trying again.",
                true,
            );
            return;
        }
        if draft.drawing_mode == CurveDrawingMode::Rectangle
            && draft.points_mm.len() >= 2
            && !draft.can_finish()
        {
            self.set_status(
                "Rectangle needs width and height · Ctrl+Z to choose a new opposite corner.",
                true,
            );
            return;
        }
        if draft.points_mm.len() >= 64 {
            self.set_status("A curve draft can contain at most 64 vertices.", true);
            return;
        }
        draft.points_mm.push(point_mm);
        let point_count = draft.points_mm.len();
        let kind = draft.kind;
        if draft.can_finish()
            && (draft.drawing_mode == CurveDrawingMode::Rectangle
                || matches!(
                    kind,
                    PrimitiveKind::LineCurve
                        | PrimitiveKind::CircleCurve
                        | PrimitiveKind::EllipseCurve
                        | PrimitiveKind::ArcCurve
                ))
        {
            self.finish_curve_draft();
        } else if draft.drawing_mode == CurveDrawingMode::Rectangle && point_count == 2 {
            self.set_status(
                "Rectangle needs width and height · Ctrl+Z to choose a new opposite corner.",
                true,
            );
        } else if kind == PrimitiveKind::EllipseCurve && point_count == 2 {
            self.set_status(
                "Ellipse major axis set · click the minor-axis distance.",
                false,
            );
        } else if kind == PrimitiveKind::EllipseCurve && point_count == 3 {
            self.set_status(
                "The ellipse minor axis needs a non-zero distance from the major axis · Ctrl+Z to retry.",
                true,
            );
        } else if kind == PrimitiveKind::ArcCurve && point_count == 2 {
            self.set_status(
                "Arc start set · click the counter-clockwise endpoint.",
                false,
            );
        } else if kind == PrimitiveKind::ArcCurve && point_count == 3 {
            self.set_status(
                "Arc endpoint must differ from its start angle · Ctrl+Z to retry.",
                true,
            );
        } else {
            let label = if kind == PrimitiveKind::PolylineCurve {
                "profile"
            } else {
                "polyline"
            };
            self.set_status(
                format!(
                    "Added {label} point {point_count} · click to continue or finish the curve."
                ),
                false,
            );
        }
    }

    fn finish_curve_draft(&mut self) {
        let Some(draft) = self.curve_draft.clone() else {
            return;
        };
        if !draft.can_finish() {
            if draft.drawing_mode == CurveDrawingMode::Rectangle {
                self.set_status(
                    if draft.points_mm.len() < 2 {
                        "Rectangle needs an opposite corner."
                    } else {
                        "Rectangle needs non-zero width and height."
                    },
                    true,
                );
                return;
            }
            if draft.kind == PrimitiveKind::EllipseCurve && draft.points_mm.len() >= 3 {
                self.set_status(
                    "The ellipse minor axis needs a non-zero distance from the major axis.",
                    true,
                );
                return;
            }
            if draft.kind == PrimitiveKind::ArcCurve && draft.points_mm.len() >= 3 {
                self.set_status("Arc endpoint must differ from its start angle.", true);
                return;
            }
            let minimum = match draft.kind {
                PrimitiveKind::PolylineCurve
                | PrimitiveKind::EllipseCurve
                | PrimitiveKind::ArcCurve => 3,
                _ => 2,
            };
            self.set_status(
                format!("Add at least {minimum} distinct points before finishing."),
                true,
            );
            return;
        }
        let model = curve_model_from_draft(&draft);
        match model.and_then(|model| self.add_scene_model(model)) {
            Ok(_) => {
                let name = draft.kind.display_name();
                let point_count = draft.points_mm.len();
                self.curve_draft = None;
                self.set_status(
                    format!("Created {name} from {point_count} viewport points · click to draw another."),
                    false,
                );
            }
            Err(error) => self.set_status(format!("Could not create curve: {error}"), true),
        }
    }

    fn undo_curve_draft_point(&mut self) -> bool {
        let Some(draft) = self.curve_draft.as_mut() else {
            return false;
        };
        draft.points_mm.pop();
        let remaining = draft.points_mm.len();
        if remaining == 0 {
            self.curve_draft = None;
            self.set_status("Curve draft cleared.", false);
        } else {
            self.set_status(
                format!("Removed the last curve point · {remaining} point(s) remain."),
                false,
            );
        }
        true
    }

    fn delete_scene_object(&mut self, id: u64) {
        let Some(index) = self
            .scene_objects
            .iter()
            .position(|item| item.data.id == id)
        else {
            return;
        };
        if self.scene_objects[index].layer_locked || self.scene_objects[index].data.locked {
            self.set_status("Unlock this object and its layer before deleting it.", true);
            return;
        }
        let object = self.scene_objects[index].data;
        self.record_scene_edit(SceneEdit::Delete { index, object });
        self.scene_objects.remove(index);
        self.selected_object_ids.remove(&id);
        if self.selected_object_id == Some(id) {
            if let Some(next_id) = self.selected_object_ids.iter().next().copied() {
                self.load_scene_item_properties(next_id);
            } else {
                self.clear_scene_selection();
                self.reset_editor_tool();
            }
        }
        self.set_status(format!("Deleted object {id}"), false);
    }

    fn delete_selected_scene_objects(&mut self) {
        let objects: Vec<_> = self
            .scene_objects
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                self.selected_object_ids.contains(&item.data.id) && item.is_selectable()
            })
            .map(|(index, item)| (index, item.data))
            .collect();
        if objects.is_empty() {
            self.set_status("Select visible, unlocked objects to delete.", true);
            return;
        }

        let deleted_ids: BTreeSet<_> = objects.iter().map(|(_, object)| object.id).collect();
        let count = objects.len();
        let edit = SceneEdit::DeleteMany { objects };
        edit.apply(&mut self.scene_objects, true);
        self.record_scene_edit(edit);
        self.selected_object_ids
            .retain(|id| !deleted_ids.contains(id));
        if self
            .selected_object_id
            .is_some_and(|id| deleted_ids.contains(&id))
        {
            self.selected_object_id = None;
        }
        self.refresh_editor_after_history();
        if self.selected_object_id.is_none() {
            self.reset_editor_tool();
        }
        self.set_status(format!("Deleted {count} selected object(s)."), false);
    }

    fn duplicate_selected_scene_objects(&mut self, delta_mm: [f64; 3]) {
        let selected: Vec<_> = self
            .scene_objects
            .iter()
            .filter(|item| self.selected_object_ids.contains(&item.data.id) && item.is_selectable())
            .map(|item| item.data)
            .collect();
        if selected.is_empty() {
            self.set_status("Select one or more objects before copying.", true);
            return;
        }
        self.copy_session = None;
        self.interaction_mode = InteractionMode::Select;
        self.append_scene_copies(&selected, delta_mm, true);
    }

    fn append_scene_copies(
        &mut self,
        sources: &[SceneObjectData],
        delta_mm: [f64; 3],
        select_copies: bool,
    ) -> bool {
        if sources.is_empty() {
            self.set_status("Select one or more objects before copying.", true);
            return false;
        }
        if sources.iter().any(|source| {
            !self
                .scene_objects
                .iter()
                .any(|item| item.data.id == source.id && item.is_selectable())
        }) {
            self.set_status("Hidden or locked objects cannot be copied.", true);
            return false;
        }
        if self.scene_objects.len().saturating_add(sources.len()) > super::MAX_SCENE_OBJECTS {
            self.set_status(
                format!(
                    "Copy would exceed the project limit of {} objects.",
                    super::MAX_SCENE_OBJECTS
                ),
                true,
            );
            return false;
        }
        let (copies, next_object_id, next_group_id) = match duplicate_scene_object_data(
            sources,
            self.next_object_id,
            self.next_group_id,
            delta_mm,
        ) {
            Ok(result) => result,
            Err(error) => {
                self.set_status(format!("Could not copy selection: {error}"), true);
                return false;
            }
        };
        if copies.is_empty() {
            return false;
        }

        let count = copies.len();
        self.record_scene_edit(SceneEdit::AddMany {
            objects: copies.clone(),
        });
        self.scene_objects
            .extend(copies.iter().copied().map(scene_item_from_model));
        self.sync_scene_layer_state();
        self.next_object_id = next_object_id;
        self.next_group_id = next_group_id;
        if select_copies {
            self.selected_object_ids = copies.iter().map(|object| object.id).collect();
            if let Some(first_id) = copies.first().map(|object| object.id) {
                self.load_scene_item_properties(first_id);
            }
            self.set_status(
                format!(
                    "Copied {count} object(s) by {:.3}, {:.3}, {:.3} mm.",
                    delta_mm[0], delta_mm[1], delta_mm[2]
                ),
                false,
            );
        } else {
            self.set_status(
                format!(
                    "Placed {count} copied object(s) · click another target or press Esc to finish."
                ),
                false,
            );
        }
        true
    }

    fn begin_interactive_copy(&mut self) {
        let source_objects: Vec<_> = self
            .scene_objects
            .iter()
            .filter(|item| self.selected_object_ids.contains(&item.data.id) && item.is_selectable())
            .map(|item| item.data)
            .collect();
        if source_objects.is_empty() {
            self.set_status("Select one or more objects before starting Copy.", true);
            return;
        }
        self.cancel_gumball_transform();
        self.selection_drag = None;
        self.curve_draft = None;
        self.copy_session = Some(CopySession {
            source_objects,
            base_point_mm: None,
        });
        self.interaction_mode = InteractionMode::Copy;
        self.set_status(
            "Copy · click a base point, then click target points to place copies. Esc finishes.",
            false,
        );
    }

    fn finish_interactive_copy(&mut self) {
        self.copy_session = None;
        self.interaction_mode = InteractionMode::Select;
        self.set_status("Copy finished · source objects remain selected.", false);
    }

    fn handle_copy_viewport_click(&mut self, point_mm: [f64; 3]) {
        let Some(session) = self.copy_session.as_mut() else {
            self.interaction_mode = InteractionMode::Select;
            return;
        };
        if let Some(base_point_mm) = session.base_point_mm {
            let delta_mm = std::array::from_fn(|axis| point_mm[axis] - base_point_mm[axis]);
            let source_objects = session.source_objects.clone();
            self.append_scene_copies(&source_objects, delta_mm, false);
        } else {
            session.base_point_mm = Some(point_mm);
            self.set_status(
                format!(
                    "Copy base set at {:.2}, {:.2}, {:.2} mm · click a target; keep clicking to repeat.",
                    point_mm[0], point_mm[1], point_mm[2]
                ),
                false,
            );
        }
    }

    fn copy_viewport_preview(&self, target: Option<SnappedPoint>) -> CopyViewportPreview {
        let Some(session) = &self.copy_session else {
            return CopyViewportPreview::default();
        };
        let base_point_mm = session.base_point_mm;
        let target_point_mm = target.map(|point| point.position_mm);
        let mut preview = CopyViewportPreview {
            base_point_mm,
            target_point_mm,
            ..Default::default()
        };
        let (Some(base), Some(target)) = (base_point_mm, target_point_mm) else {
            return preview;
        };
        let delta_mm = std::array::from_fn(|axis| target[axis] - base[axis]);
        for (index, source) in session.source_objects.iter().enumerate() {
            let Some(mut item) = self
                .scene_objects
                .iter()
                .find(|item| item.data.id == source.id)
                .cloned()
            else {
                continue;
            };
            let preview_id = u64::MAX.saturating_sub(index as u64);
            item.data.id = preview_id;
            translate_scene_item(&mut item, delta_mm);
            preview.selected_ids.insert(preview_id);
            preview.objects.push(item);
        }
        preview
    }

    fn default_copy_delta_mm(&self) -> [f64; 3] {
        [
            if self.grid_snap_enabled {
                self.grid_snap_spacing_mm.max(1.0)
            } else {
                1.0
            },
            0.0,
            0.0,
        ]
    }

    fn move_selected_scene_objects(&mut self, delta_mm: [f64; 3]) {
        let movable_ids: BTreeSet<_> = self
            .scene_objects
            .iter()
            .filter(|item| self.selected_object_ids.contains(&item.data.id) && item.is_selectable())
            .map(|item| item.data.id)
            .collect();
        translate_scene_items(&mut self.scene_objects, &movable_ids, delta_mm);
        if let Some(id) = self.selected_object_id {
            if let Some(item) = self.scene_objects.iter().find(|item| item.data.id == id) {
                self.transform = item.data.model.transform;
                self.analysis = item.analysis;
            }
        }
    }

    fn move_selected_scene_objects_snapped(
        &mut self,
        raw_delta_mm: [f64; 3],
        camera: SceneCamera,
        constrained_axes: Option<[bool; 3]>,
    ) {
        let movable_ids: BTreeSet<_> = self
            .scene_objects
            .iter()
            .filter(|item| self.selected_object_ids.contains(&item.data.id) && item.is_selectable())
            .map(|item| item.data.id)
            .collect();
        let Some(anchor_mm) = scene_selection_origin(&self.scene_objects, &movable_ids) else {
            return;
        };
        let (delta_mm, snap_kind) = snapped_transform_delta(
            anchor_mm.map(f64::from),
            raw_delta_mm,
            camera,
            &self.scene_objects,
            &movable_ids,
            self.grid_snap_enabled,
            self.object_snaps,
            self.grid_snap_spacing_mm,
            constrained_axes,
        );
        self.move_selected_scene_objects(delta_mm);
        let status = match snap_kind {
            SnapKind::None => "Moving selection.".to_owned(),
            SnapKind::Grid => "Move snapped to the construction grid.".to_owned(),
            SnapKind::CurveVertex => "Move snapped to a curve vertex.".to_owned(),
            SnapKind::CurveMidpoint => "Move snapped to a curve midpoint.".to_owned(),
            SnapKind::CurveCenter => "Move snapped to a curve center.".to_owned(),
            SnapKind::CurveEdge => "Move snapped to a curve edge.".to_owned(),
        };
        self.set_status(status, false);
    }

    fn transform_selected_scene_objects(
        &mut self,
        rotation_delta_deg: [f64; 3],
        scale_factor: f64,
    ) -> Result<usize, Box<dyn Error>> {
        if self.selected_object_ids.is_empty() {
            return Err("select one or more objects first".into());
        }
        if rotation_delta_deg.iter().any(|value| !value.is_finite()) {
            return Err("rotation values must be finite degrees".into());
        }
        if !scale_factor.is_finite() || scale_factor <= 0.0 {
            return Err("scale factor must be a finite positive value".into());
        }
        let movable_ids: BTreeSet<_> = self
            .scene_objects
            .iter()
            .filter(|item| self.selected_object_ids.contains(&item.data.id) && item.is_selectable())
            .map(|item| item.data.id)
            .collect();
        if movable_ids.is_empty() {
            return Err("selected objects are hidden or locked".into());
        }
        if rotation_delta_deg == [0.0; 3] && scale_factor == 1.0 {
            return Ok(movable_ids.len());
        }
        let pivot = scene_selection_origin(&self.scene_objects, &movable_ids)
            .ok_or("could not determine the selected objects' transform center")?
            .map(f64::from);
        let mut staged = Vec::new();
        for (index, item) in self.scene_objects.iter().enumerate() {
            if !movable_ids.contains(&item.data.id) {
                continue;
            }
            let before = item.data;
            let transform = transform_about_world_pivot(
                before.model.transform,
                pivot,
                rotation_delta_deg,
                scale_factor,
            )?;
            let after = SceneObjectData {
                id: before.id,
                model: before.model.with_transform(transform)?,
                layer_id: before.layer_id,
                visible: before.visible,
                locked: before.locked,
                name: before.name,
                group_id: before.group_id,
            };
            let replacement = build_scene_item(after, self.tessellation_linear_deflection_mm, self.tessellation_angular_deflection_rad)?;
            staged.push((index, before, after, replacement));
        }
        let changes = staged
            .iter()
            .map(|(_, before, after, _)| (*before, *after))
            .collect();
        self.record_scene_edit(SceneEdit::ReplaceMany { changes });
        let count = staged.len();
        for (index, _, _, replacement) in staged {
            self.scene_objects[index] = replacement;
        }
        self.refresh_editor_after_history();
        Ok(count)
    }

    fn update_gumball_transform(&mut self, camera: SceneCamera, pointer: Pos2) {
        let Some((handle, last_pointer, pivot_world_mm)) = self
            .gumball_transform_drag
            .as_ref()
            .map(|drag| (drag.handle, drag.last_pointer, drag.pivot_world_mm))
        else {
            return;
        };
        let (rotation_delta_deg, scale_factor) = match handle {
            GumballHandle::RotateAxis(axis) => {
                let origin = pivot_world_mm.map(|value| value as f32);
                let delta = camera
                    .gumball_rotation_angle(origin, axis, last_pointer)
                    .zip(camera.gumball_rotation_angle(origin, axis, pointer))
                    .map(|(start, end)| {
                        let delta = (end - start + std::f32::consts::PI)
                            .rem_euclid(std::f32::consts::TAU)
                            - std::f32::consts::PI;
                        f64::from(delta).to_degrees()
                    });
                let Some(delta) = delta else {
                    if let Some(drag) = &mut self.gumball_transform_drag {
                        drag.last_pointer = pointer;
                    }
                    return;
                };
                let mut rotation = [0.0; 3];
                rotation[axis] = delta;
                (rotation, 1.0)
            }
            GumballHandle::ScaleAxis(axis) => {
                let Some(factor) = camera.gumball_scale_factor(axis, pointer - last_pointer) else {
                    if let Some(drag) = &mut self.gumball_transform_drag {
                        drag.last_pointer = pointer;
                    }
                    return;
                };
                ([0.0; 3], factor)
            }
            GumballHandle::MoveAxis(_) | GumballHandle::MovePlane(_, _) => return,
        };
        if rotation_delta_deg.iter().any(|angle| angle.abs() > 1e-7)
            || (scale_factor - 1.0).abs() > 1e-7
        {
            self.apply_preview_group_transform(pivot_world_mm, rotation_delta_deg, scale_factor);
        }
        if let Some(drag) = &mut self.gumball_transform_drag {
            drag.last_pointer = pointer;
        }
    }

    fn apply_preview_group_transform(
        &mut self,
        pivot_world_mm: [f64; 3],
        rotation_delta_deg: [f64; 3],
        scale_factor: f64,
    ) {
        let rotation_delta = rotation_matrix_from_euler(rotation_delta_deg);
        for item in &mut self.scene_objects {
            if !self.selected_object_ids.contains(&item.data.id) || !item.is_selectable() {
                continue;
            }
            let Ok(transform) = transform_about_world_pivot(
                item.data.model.transform,
                pivot_world_mm,
                rotation_delta_deg,
                scale_factor,
            ) else {
                continue;
            };
            let Ok(model) = item.data.model.with_transform(transform) else {
                continue;
            };
            item.data.model = model;
            for vertex in &mut item.mesh.vertices {
                let point = vertex.map(f64::from);
                let relative = std::array::from_fn(|axis| point[axis] - pivot_world_mm[axis]);
                let rotated = apply_rotation_matrix(rotation_delta, relative);
                *vertex = std::array::from_fn(|axis| {
                    (pivot_world_mm[axis] + rotated[axis] * scale_factor) as f32
                });
            }
            for face in &mut item.mesh.faces {
                let normal = apply_rotation_matrix(rotation_delta, face.normal.map(f64::from));
                let magnitude = normal.iter().map(|value| value * value).sum::<f64>().sqrt();
                if magnitude > f64::EPSILON {
                    face.normal = normal.map(|value| (value / magnitude) as f32);
                }
            }
            if let Some(analysis) = &mut item.analysis {
                analysis.length_mm *= scale_factor;
                analysis.volume_mm3 *= scale_factor.powi(3);
                analysis.surface_area_mm2 *= scale_factor.powi(2);
                if !item.data.model.kind.is_curve() {
                    analysis.center_of_mass_mm = transform_world_point(
                        analysis.center_of_mass_mm,
                        pivot_world_mm,
                        rotation_delta,
                        scale_factor,
                    );
                }
                analysis.bounds_mm = transform_bounds(
                    analysis.bounds_mm,
                    pivot_world_mm,
                    rotation_delta,
                    scale_factor,
                );
            }
        }
        if let Some(id) = self.selected_object_id {
            if let Some(item) = self.scene_objects.iter().find(|item| item.data.id == id) {
                self.transform = item.data.model.transform;
                self.analysis = item.analysis;
            }
        }
    }

    fn finish_gumball_transform(&mut self) {
        let Some(drag) = self.gumball_transform_drag.take() else {
            return;
        };
        let mut staged = Vec::new();
        for before in drag.before {
            let Some(index) = self
                .scene_objects
                .iter()
                .position(|item| item.data.id == before.id)
            else {
                continue;
            };
            let after = self.scene_objects[index].data;
            if before != after {
                staged.push((index, before, after, scene_item_from_model(after)));
            }
        }
        if staged.is_empty() {
            return;
        }
        let changes = staged
            .iter()
            .map(|(_, before, after, _)| (*before, *after))
            .collect();
        let count = staged.len();
        let mode = drag.handle;
        self.record_scene_edit(SceneEdit::ReplaceMany { changes });
        for (index, _, _, item) in staged {
            self.scene_objects[index] = item;
        }
        self.refresh_editor_after_history();
        let verb = match mode {
            GumballHandle::RotateAxis(_) => "Rotated",
            GumballHandle::ScaleAxis(_) => "Scaled",
            GumballHandle::MoveAxis(_) | GumballHandle::MovePlane(_, _) => "Transformed",
        };
        self.set_status(
            format!("{verb} {count} selected object(s) with the gumball."),
            false,
        );
    }

    fn cancel_gumball_transform(&mut self) {
        if let Some(drag) = self.gumball_transform_drag.take() {
            for before in drag.before {
                if let Some(item) = self
                    .scene_objects
                    .iter_mut()
                    .find(|item| item.data.id == before.id)
                {
                    *item = scene_item_from_model(before);
                }
            }
            self.refresh_editor_after_history();
        }
        self.dragging_gumball_handle = None;
    }

    fn set_status(&mut self, message: impl Into<String>, is_error: bool) {
        self.status = message.into();
        self.status_is_error = is_error;
    }

    fn reset_view(&mut self) {
        self.viewports = [
            ViewportCameraState::for_preset(ViewPreset::Top),
            ViewportCameraState::for_preset(ViewPreset::Front),
            ViewportCameraState::for_preset(ViewPreset::Right),
            ViewportCameraState::for_preset(ViewPreset::Isometric),
        ];
        self.active_view = 3;
    }
}

impl eframe::App for CadApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // Smooth camera interpolation
        let dt = ui.ctx().input(|input| input.unstable_dt).max(1.0 / 120.0);
        for viewport in &mut self.viewports {
            viewport.lerp_towards_target(self.navigation_smooth_speed, dt);
        }

        let history_shortcut = ui.input(|input| {
            if !input.modifiers.command {
                None
            } else if input.key_pressed(egui::Key::Z) {
                Some(input.modifiers.shift)
            } else if input.key_pressed(egui::Key::Y) {
                Some(true)
            } else {
                None
            }
        });
        if self.page == AppPage::Editor
            && !self.new_project_confirm_open
            && !self.command_palette_open
        {
            if let Some(redo) = history_shortcut {
                if redo {
                    self.redo_scene_edit();
                } else if !self.undo_curve_draft_point() {
                    self.undo_scene_edit();
                } else {
                    // A pending curve point is the newest edit in the active command.
                }
            }
        }
        if self.page == AppPage::Editor
            && !self.new_project_confirm_open
            && !self.command_palette_open
            && ui.input(|input| input.modifiers.command && input.key_pressed(egui::Key::N))
        {
            self.request_new_project();
        }
        if self.page == AppPage::Editor
            && !self.new_project_confirm_open
            && !self.command_palette_open
            && ui.input(|input| input.modifiers.command && input.key_pressed(egui::Key::D))
        {
            self.duplicate_selected_scene_objects(self.default_copy_delta_mm());
        }
        if self.page == AppPage::Editor
            && !self.new_project_confirm_open
            && !self.command_palette_open
            && ui.input(|input| input.key_pressed(egui::Key::Escape))
        {
            if self.selection_drag.take().is_some() {
                self.set_status("Selection cancelled.", false);
            } else if self.curve_draft.is_some() {
                self.curve_draft = None;
                self.interaction_mode = InteractionMode::Select;
                self.clear_scene_selection();
                self.set_status("Command cancelled.", false);
            } else if self.interaction_mode == InteractionMode::Copy {
                self.finish_interactive_copy();
            } else if self.gumball_transform_drag.is_some() {
                self.cancel_gumball_transform();
            } else {
                // Rhino: Escape clears selection and returns to select mode
                self.interaction_mode = InteractionMode::Select;
                self.clear_scene_selection();
                self.set_status("Ready.", false);
            }
        }
        if self.page == AppPage::Editor
            && ui.input(|input| input.modifiers.command && input.key_pressed(egui::Key::K))
        {
            self.command_palette_open = true;
            self.palette_focus_pending = true;
            self.tool_search.clear();
        }
        ui.painter().rect_filled(
            ui.max_rect(),
            egui::CornerRadius::ZERO,
            MATRIX_BG,
        );
        ui.vertical(|ui| {
            if self.page == AppPage::ProjectManager {
                self.show_project_manager(ui);
            } else {
                self.show_editor(ui);
            }
        });
        self.show_new_project_confirmation(ui.ctx());
        self.show_command_palette(ui.ctx());
    }
}

impl CadApp {
    fn show_project_manager(&mut self, ui: &mut egui::Ui) {
        egui::Frame::new()
            .fill(SURFACE)
            .inner_margin(egui::Margin::same(20))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("OJ").size(20.0).strong().color(ACCENT));
                    ui.vertical(|ui| {
                        ui.heading("Open Jewel CAD");
                        ui.label(egui::RichText::new("Project workspace").color(Color32::GRAY));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Open project…").clicked() {
                            self.open_project();
                        }
                        if ui.button("＋  New project").clicked() {
                            self.create_project_dialog();
                        }
                    });
                });
            });
        ui.add_space(14.0);

        let body_height = (ui.available_height() - 42.0).max(240.0);
        let content_width = ui.available_width();
        let left_width = ((content_width - 12.0) * 0.59)
            .max(300.0)
            .min(content_width - 312.0);
        let right_width = (content_width - left_width - 12.0).max(280.0);
        ui.allocate_ui_with_layout(
            Vec2::new(content_width, body_height),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(left_width, body_height),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            egui::Frame::new()
                                .fill(CARD)
                                .stroke(Stroke::new(1.0, EDGE))
                                .corner_radius(egui::CornerRadius::same(12))
                                .inner_margin(16)
                                .show(ui, |ui| {
                                    ui.set_min_size(Vec2::new(
                                        (left_width - 32.0).max(100.0),
                                        (body_height - 32.0).max(100.0),
                                    ));
                                    ui.heading("Recent projects");
                                    ui.label("Pick up where you left off.");
                                    ui.add_space(8.0);
                                    if self.recent_projects.is_empty() {
                                        ui.add_space(20.0);
                                        ui.label("No recent projects yet.");
                                        ui.label("Create a project or open an existing .ojcad file.");
                                    } else {
                                        let recent = self.recent_projects.clone();
                                        egui::ScrollArea::vertical()
                                            .id_salt("recent-project-list")
                                            .auto_shrink([false, false])
                                            .max_height((body_height - 120.0).max(150.0))
                                            .show(ui, |ui| {
                                                for path in recent {
                                                    ui.add_space(4.0);
                                                    egui::Frame::new()
                                                        .fill(SURFACE)
                                                        .corner_radius(egui::CornerRadius::same(8))
                                                        .inner_margin(10)
                                                        .show(ui, |ui| {
                                                            ui.horizontal(|ui| {
                                                                ui.vertical(|ui| {
                                                                    ui.label(egui::RichText::new(file_name(&path)).strong());
                                                                    ui.label(egui::RichText::new(path.parent().unwrap_or(Path::new("")).display().to_string()).small().color(Color32::GRAY));
                                                                });
                                                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                                    if ui.small_button("Remove").clicked() {
                                                                        self.remove_recent_project(&path);
                                                                    }
                                                                    if ui.button("Open").clicked() {
                                                                        self.open_project_path(path.clone());
                                                                    }
                                                                });
                                                            });
                                                        });
                                                }
                                            });
                                    }
                                });
                        },
                    );

                    ui.add_space(12.0);
                    ui.allocate_ui_with_layout(
                        Vec2::new(right_width, body_height),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            egui::Frame::new()
                                .fill(CARD)
                                .stroke(Stroke::new(1.0, EDGE))
                                .corner_radius(egui::CornerRadius::same(12))
                                .inner_margin(16)
                                .show(ui, |ui| {
                                    ui.set_min_size(Vec2::new(
                                        (right_width - 32.0).max(100.0),
                                        (body_height - 32.0).max(100.0),
                                    ));
                                    self.show_file_browser(ui, body_height);
                                });
                        },
                    );
                });
            },
        );
        self.show_status_bar(ui);
    }

    fn show_file_browser(&mut self, ui: &mut egui::Ui, body_height: f32) {
        ui.horizontal(|ui| {
            ui.heading("Project files");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(self.project_folder.is_some(), egui::Button::new("Refresh"))
                    .clicked()
                {
                    self.refresh_project_folder();
                }
                if ui.small_button("Choose folder…").clicked() {
                    self.choose_project_folder();
                }
            });
        });
        if let Some(folder) = &self.project_folder {
            ui.label(
                egui::RichText::new(folder.display().to_string())
                    .small()
                    .color(Color32::GRAY),
            );
            ui.add_space(6.0);
            ui.add(
                egui::TextEdit::singleline(&mut self.folder_filter).hint_text("Filter this folder"),
            );
            let filter = self.folder_filter.to_lowercase();
            let projects: Vec<_> = self
                .folder_projects
                .iter()
                .filter(|path| file_name(path).to_lowercase().contains(&filter))
                .cloned()
                .collect();
            egui::ScrollArea::vertical()
                .id_salt("folder-project-list")
                .auto_shrink([false, false])
                .max_height((body_height - 140.0).max(160.0))
                .show(ui, |ui| {
                    if projects.is_empty() {
                        ui.add_space(12.0);
                        ui.label(if self.folder_projects.is_empty() {
                            "No .ojcad projects in this folder."
                        } else {
                            "No projects match this filter."
                        });
                    }
                    for path in projects {
                        let name = file_name(&path);
                        if ui.selectable_label(false, format!("◇  {name}")).clicked() {
                            self.open_project_path(path);
                        }
                    }
                });
        } else {
            ui.add_space(12.0);
            ui.label("Choose a folder to browse its .ojcad projects.");
            ui.label("Your files stay where you saved them.");
        }
    }

    fn show_editor(&mut self, ui: &mut egui::Ui) {
        egui::Frame::new()
            .fill(SURFACE)
            .inner_margin(egui::Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("← Projects").clicked() {
                        self.page = AppPage::ProjectManager;
                    }
                    ui.separator();
                    ui.vertical(|ui| {
                        let title = if self.project_path.is_empty() {
                            "Untitled project".to_owned()
                        } else {
                            file_name(Path::new(&self.project_path))
                        };
                        ui.label(egui::RichText::new(title).strong());
                        ui.label(
                            egui::RichText::new(&self.project_path)
                                .small()
                                .color(Color32::GRAY),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.menu_button("Export", |ui| {
                            if ui.button("Binary STL…").clicked() {
                                ui.close();
                                self.export_current_mesh(MeshExportFormat::BinaryStl);
                            }
                            if ui.button("Wavefront OBJ…").clicked() {
                                ui.close();
                                self.export_current_mesh(MeshExportFormat::Obj);
                            }
                        });
                        if ui.button("Regenerate").clicked() {
                            self.regenerate();
                        }
                        if ui
                            .add_enabled(
                                !self.selected_object_ids.is_empty(),
                                egui::Button::new("Duplicate"),
                            )
                            .on_hover_text(
                                "Copy selected objects along X · Ctrl+D uses 1 mm or the active grid step, whichever is larger",
                            )
                            .clicked()
                        {
                            self.duplicate_selected_scene_objects(self.default_copy_delta_mm());
                        }
                        if ui.button("Find tool  Ctrl+K").clicked() {
                            self.command_palette_open = true;
                            self.palette_focus_pending = true;
                            self.tool_search.clear();
                        }
                        if ui.button("Save as…").clicked() {
                            self.save_project_as();
                        }
                        if ui.button("Save").clicked() {
                            self.save_project();
                        }
                        if ui.button("Open…").clicked() {
                            self.open_project();
                        }
                        if ui.button("New").clicked() {
                            self.request_new_project();
                        }
                        if ui
                            .add_enabled(!self.undo_stack.is_empty(), egui::Button::new("Undo"))
                            .clicked()
                        {
                            self.undo_scene_edit();
                        }
                        if ui
                            .add_enabled(!self.redo_stack.is_empty(), egui::Button::new("Redo"))
                            .clicked()
                        {
                            self.redo_scene_edit();
                        }
                    });
                });
            });

        let body_height = (ui.available_height() - 76.0).max(260.0);
        let full_width = ui.available_width();
        let toolbox_width = 172.0;
        let properties_width = 330.0;
        let preview_width = (full_width - toolbox_width - properties_width - 24.0).max(320.0);
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(toolbox_width, body_height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| self.show_toolbox(ui, toolbox_width, body_height),
            );
            ui.add_space(8.0);
            ui.allocate_ui_with_layout(
                Vec2::new(preview_width, body_height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| self.show_preview(ui),
            );
            ui.add_space(8.0);
            ui.allocate_ui_with_layout(
                Vec2::new(properties_width, body_height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| self.show_properties(ui, properties_width, body_height),
            );
        });
        self.show_command_line(ui);
        self.show_status_bar(ui);
    }

    fn show_toolbox(&mut self, ui: &mut egui::Ui, panel_width: f32, panel_height: f32) {
        egui::Frame::new()
            .fill(CARD)
            .stroke(Stroke::new(1.0, EDGE))
            .corner_radius(egui::CornerRadius::same(10))
            .inner_margin(12)
            .show(ui, |ui| {
                ui.set_min_size(Vec2::new(
                    (panel_width - 24.0).max(100.0),
                    (panel_height - 24.0).max(100.0),
                ));
                ui.heading("Create");
                ui.label(
                    egui::RichText::new("Curve → surface → solid")
                        .small()
                        .color(Color32::GRAY),
                );
                ui.add_space(8.0);
                let mut selected_kind = None;
                let mut selected_rectangle = false;
                egui::CollapsingHeader::new("1 · Curves")
                    .default_open(self.kind.is_curve())
                    .show(ui, |ui| {
                        if ui
                            .selectable_label(
                                self.kind == PrimitiveKind::PolylineCurve
                                    && self.curve_drawing_mode == CurveDrawingMode::Points,
                                "Closed polyline",
                            )
                            .clicked()
                        {
                            selected_kind = Some(PrimitiveKind::PolylineCurve);
                        }
                        if ui
                            .selectable_label(
                                self.kind == PrimitiveKind::PolylineCurve
                                    && self.curve_drawing_mode == CurveDrawingMode::Rectangle,
                                "Rectangle",
                            )
                            .clicked()
                        {
                            selected_rectangle = true;
                        }
                        if ui
                            .selectable_label(self.kind == PrimitiveKind::LineCurve, "Line")
                            .clicked()
                        {
                            selected_kind = Some(PrimitiveKind::LineCurve);
                        }
                        if ui
                            .selectable_label(
                                self.kind == PrimitiveKind::OpenPolylineCurve,
                                "Open polyline",
                            )
                            .clicked()
                        {
                            selected_kind = Some(PrimitiveKind::OpenPolylineCurve);
                        }
                        if ui
                            .selectable_label(
                                self.kind == PrimitiveKind::BezierCurve,
                                "Cubic Bezier",
                            )
                            .clicked()
                        {
                            selected_kind = Some(PrimitiveKind::BezierCurve);
                        }
                        if ui
                            .selectable_label(self.kind == PrimitiveKind::ArcCurve, "Arc")
                            .clicked()
                        {
                            selected_kind = Some(PrimitiveKind::ArcCurve);
                        }
                        if ui
                            .selectable_label(self.kind == PrimitiveKind::CircleCurve, "Circle")
                            .clicked()
                        {
                            selected_kind = Some(PrimitiveKind::CircleCurve);
                        }
                        if ui
                            .selectable_label(self.kind == PrimitiveKind::EllipseCurve, "Ellipse")
                            .clicked()
                        {
                            selected_kind = Some(PrimitiveKind::EllipseCurve);
                        }
                    });
                egui::CollapsingHeader::new("2 · Surfaces")
                    .default_open(self.kind.is_surface())
                    .show(ui, |ui| {
                        if ui
                            .selectable_label(
                                self.kind == PrimitiveKind::PlanarSurface,
                                "Planar surface",
                            )
                            .clicked()
                        {
                            selected_kind = Some(PrimitiveKind::PlanarSurface);
                        }
                        if ui
                            .selectable_label(
                                self.kind == PrimitiveKind::PlanarCircleSurface,
                                "Circle disk",
                            )
                            .clicked()
                        {
                            selected_kind = Some(PrimitiveKind::PlanarCircleSurface);
                        }
                        if ui
                            .selectable_label(
                                self.kind == PrimitiveKind::PlanarEllipseSurface,
                                "Ellipse disk",
                            )
                            .clicked()
                        {
                            selected_kind = Some(PrimitiveKind::PlanarEllipseSurface);
                        }
                        for (kind, label) in [
                            (PrimitiveKind::LineSurface, "Line surface"),
                            (PrimitiveKind::OpenPolylineSurface, "Open path surface"),
                            (PrimitiveKind::BezierSurface, "Bezier surface"),
                            (
                                PrimitiveKind::RevolvedBezierSurface,
                                "Revolved Bezier surface",
                            ),
                            (PrimitiveKind::ArcSurface, "Arc surface"),
                            (PrimitiveKind::RevolvedSurface, "Revolved surface"),
                        ] {
                            if ui.selectable_label(self.kind == kind, label).clicked() {
                                selected_kind = Some(kind);
                            }
                        }
                    });
                egui::CollapsingHeader::new("3 · Solids")
                    .default_open(self.kind.is_solid())
                    .show(ui, |ui| {
                        let tools = [
                            (PrimitiveKind::Box, "Box"),
                            (PrimitiveKind::Cylinder, "Cylinder"),
                            (PrimitiveKind::Cone, "Cone"),
                            (PrimitiveKind::TruncatedCone, "Frustum"),
                            (PrimitiveKind::Ellipsoid, "Ellipsoid"),
                            (PrimitiveKind::Pipe, "Pipe"),
                            (PrimitiveKind::Sphere, "Sphere"),
                            (PrimitiveKind::Torus, "Torus"),
                            (PrimitiveKind::RingBand, "Ring band"),
                            (PrimitiveKind::RoundBrilliant, "Round brilliant"),
                            (PrimitiveKind::ExtrudedPolygon, "Extruded profile"),
                            (PrimitiveKind::ExtrudedCircle, "Extruded circle"),
                            (PrimitiveKind::ExtrudedEllipse, "Extruded ellipse"),
                            (PrimitiveKind::RevolvedSolid, "Revolved solid"),
                        ];
                        ui.columns(2, |columns| {
                            for (index, (kind, label)) in tools.into_iter().enumerate() {
                                if columns[index % 2]
                                    .selectable_label(self.kind == kind, label)
                                    .clicked()
                                {
                                    selected_kind = Some(kind);
                                }
                            }
                        });
                    });
                if let Some(kind) = selected_kind {
                    self.select_tool_kind(kind);
                }
                if selected_rectangle {
                    self.select_rectangle_tool();
                }
                ui.add_space(12.0);
                ui.separator();
                ui.label(egui::RichText::new("View").strong());
                ui.label("Drag in the perspective view to orbit.");
                ui.add(
                    egui::Slider::new(&mut self.viewports[self.active_view].zoom, 0.4..=1.6)
                        .text("Zoom"),
                );
                if ui.button("Fit model").clicked() {
                    self.fit_viewports();
                }

                // Tool options (Rhino-style command options)
                ui.add_space(8.0);
                self.show_tool_options(ui);
            });
    }

    fn show_tool_options(&mut self, ui: &mut egui::Ui) {
        let is_active = self.interaction_mode == InteractionMode::Place || self.curve_draft.is_some();
        let kind = self.kind;
        egui::CollapsingHeader::new(
            egui::RichText::new(format!("{} Options", if is_active { "⌄" } else { "►" })).color(ACCENT),
        )
        .default_open(is_active)
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new(kind.display_name())
                    .strong()
                    .color(MATRIX_TEXT),
            );
            ui.add_space(4.0);

            match kind {
                PrimitiveKind::Box => {
                    ui.horizontal(|ui| {
                        ui.label("X:");
                        ui.add(egui::DragValue::new(&mut self.parameters_mm[0]).speed(0.1).suffix(" mm").range(0.01..=10000.0));
                        ui.label("Y:");
                        ui.add(egui::DragValue::new(&mut self.parameters_mm[1]).speed(0.1).suffix(" mm").range(0.01..=10000.0));
                        ui.label("Z:");
                        ui.add(egui::DragValue::new(&mut self.parameters_mm[2]).speed(0.1).suffix(" mm").range(0.01..=10000.0));
                    });
                }
                PrimitiveKind::Cylinder => {
                    ui.horizontal(|ui| {
                        ui.label("Radius:");
                        ui.add(egui::DragValue::new(&mut self.parameters_mm[0]).speed(0.1).suffix(" mm").range(0.01..=10000.0));
                        ui.label("Height:");
                        ui.add(egui::DragValue::new(&mut self.parameters_mm[1]).speed(0.1).suffix(" mm").range(0.01..=10000.0));
                    });
                }
                PrimitiveKind::Sphere => {
                    ui.horizontal(|ui| {
                        ui.label("Radius:");
                        ui.add(egui::DragValue::new(&mut self.parameters_mm[0]).speed(0.1).suffix(" mm").range(0.01..=10000.0));
                    });
                }
                PrimitiveKind::Torus => {
                    ui.horizontal(|ui| {
                        ui.label("Major R:");
                        ui.add(egui::DragValue::new(&mut self.parameters_mm[0]).speed(0.1).suffix(" mm").range(0.01..=10000.0));
                        ui.label("Minor r:");
                        ui.add(egui::DragValue::new(&mut self.parameters_mm[1]).speed(0.1).suffix(" mm").range(0.01..=10000.0));
                    });
                }
                PrimitiveKind::Pipe => {
                    ui.horizontal(|ui| {
                        ui.label("Outer R:");
                        ui.add(egui::DragValue::new(&mut self.parameters_mm[0]).speed(0.1).suffix(" mm").range(0.01..=10000.0));
                        ui.label("Inner r:");
                        ui.add(egui::DragValue::new(&mut self.parameters_mm[1]).speed(0.1).suffix(" mm").range(0.0..=9999.0));
                        ui.label("Height:");
                        ui.add(egui::DragValue::new(&mut self.parameters_mm[2]).speed(0.1).suffix(" mm").range(0.01..=10000.0));
                    });
                }
                PrimitiveKind::Cone => {
                    ui.horizontal(|ui| {
                        ui.label("Base R:");
                        ui.add(egui::DragValue::new(&mut self.parameters_mm[0]).speed(0.1).suffix(" mm").range(0.01..=10000.0));
                        ui.label("Height:");
                        ui.add(egui::DragValue::new(&mut self.parameters_mm[1]).speed(0.1).suffix(" mm").range(0.01..=10000.0));
                    });
                }
                PrimitiveKind::TruncatedCone => {
                    ui.horizontal(|ui| {
                        ui.label("Bottom R:");
                        ui.add(egui::DragValue::new(&mut self.parameters_mm[0]).speed(0.1).suffix(" mm").range(0.01..=10000.0));
                        ui.label("Top r:");
                        ui.add(egui::DragValue::new(&mut self.parameters_mm[1]).speed(0.1).suffix(" mm").range(0.01..=10000.0));
                        ui.label("Height:");
                        ui.add(egui::DragValue::new(&mut self.parameters_mm[2]).speed(0.1).suffix(" mm").range(0.01..=10000.0));
                    });
                }
                PrimitiveKind::Ellipsoid => {
                    ui.horizontal(|ui| {
                        ui.label("Rx:");
                        ui.add(egui::DragValue::new(&mut self.parameters_mm[0]).speed(0.1).suffix(" mm").range(0.01..=10000.0));
                        ui.label("Ry:");
                        ui.add(egui::DragValue::new(&mut self.parameters_mm[1]).speed(0.1).suffix(" mm").range(0.01..=10000.0));
                        ui.label("Rz:");
                        ui.add(egui::DragValue::new(&mut self.parameters_mm[2]).speed(0.1).suffix(" mm").range(0.01..=10000.0));
                    });
                }
                PrimitiveKind::RingBand => {
                    ui.horizontal(|ui| {
                        ui.label("ID:");
                        ui.add(egui::DragValue::new(&mut self.parameters_mm[0]).speed(0.1).suffix(" mm").range(1.0..=500.0));
                        ui.label("Wall:");
                        ui.add(egui::DragValue::new(&mut self.parameters_mm[1]).speed(0.1).suffix(" mm").range(0.1..=50.0));
                        ui.label("Width:");
                        ui.add(egui::DragValue::new(&mut self.parameters_mm[2]).speed(0.1).suffix(" mm").range(0.5..=100.0));
                    });
                }
                PrimitiveKind::RoundBrilliant => {
                    ui.horizontal(|ui| {
                        ui.label("Girdle:");
                        ui.add(egui::DragValue::new(&mut self.parameters_mm[0]).speed(0.1).suffix(" mm").range(0.5..=100.0));
                        ui.label("Height:");
                        ui.add(egui::DragValue::new(&mut self.parameters_mm[1]).speed(0.1).suffix(" mm").range(0.5..=100.0));
                        ui.label("Table:");
                        ui.add(egui::DragValue::new(&mut self.parameters_mm[2]).speed(0.1).suffix(" mm").range(0.1..=99.0));
                    });
                }
                PrimitiveKind::LineCurve => {
                    ui.label("Click start point, then end point.");
                    ui.add_space(2.0);
                    ui.label("Shift = constrain to axes");
                }
                PrimitiveKind::PolylineCurve => {
                    ui.label("Click vertices. Double-click or Enter to close.");
                    ui.add_space(2.0);
                    ui.label("Ctrl+Z = undo last point");
                }
                PrimitiveKind::OpenPolylineCurve => {
                    ui.label("Click vertices. Double-click or Finish to end.");
                    ui.add_space(2.0);
                    ui.label("Ctrl+Z = undo last point");
                }
                PrimitiveKind::BezierCurve => {
                    ui.label("Click 4 control points: start, cp1, cp2, end");
                    ui.add_space(2.0);
                }
                PrimitiveKind::ArcCurve => {
                    ui.label("Click center, start, then CCW endpoint");
                }
                PrimitiveKind::CircleCurve => {
                    ui.label("Click center, then circumference point");
                }
                PrimitiveKind::EllipseCurve => {
                    ui.label("Click center, major axis end, then minor axis end");
                }
                PrimitiveKind::PlanarSurface => {
                    ui.label("Requires a closed curve in scene.");
                }
                PrimitiveKind::LineSurface => {
                    ui.horizontal(|ui| {
                        ui.label("Distance:");
                        ui.add(egui::DragValue::new(&mut self.parameters_mm[0]).speed(0.1).suffix(" mm").range(0.01..=10000.0));
                    });
                    ui.horizontal(|ui| {
                        ui.label("Dir X:");
                        ui.add(egui::DragValue::new(&mut self.transform.translation_mm[0]).speed(0.1).range(-1.0..=1.0));
                        ui.label("Y:");
                        ui.add(egui::DragValue::new(&mut self.transform.translation_mm[1]).speed(0.1).range(-1.0..=1.0));
                        ui.label("Z:");
                        ui.add(egui::DragValue::new(&mut self.transform.translation_mm[2]).speed(0.1).range(-1.0..=1.0));
                    });
                }
                PrimitiveKind::OpenPolylineSurface => {
                    ui.horizontal(|ui| {
                        ui.label("Distance:");
                        ui.add(egui::DragValue::new(&mut self.parameters_mm[0]).speed(0.1).suffix(" mm").range(0.01..=10000.0));
                    });
                    ui.horizontal(|ui| {
                        ui.label("Dir X:");
                        ui.add(egui::DragValue::new(&mut self.transform.translation_mm[0]).speed(0.1).range(-1.0..=1.0));
                        ui.label("Y:");
                        ui.add(egui::DragValue::new(&mut self.transform.translation_mm[1]).speed(0.1).range(-1.0..=1.0));
                        ui.label("Z:");
                        ui.add(egui::DragValue::new(&mut self.transform.translation_mm[2]).speed(0.1).range(-1.0..=1.0));
                    });
                }
                PrimitiveKind::BezierSurface => {
                    ui.horizontal(|ui| {
                        ui.label("Distance:");
                        ui.add(egui::DragValue::new(&mut self.parameters_mm[0]).speed(0.1).suffix(" mm").range(0.01..=10000.0));
                    });
                    ui.horizontal(|ui| {
                        ui.label("Dir X:");
                        ui.add(egui::DragValue::new(&mut self.transform.translation_mm[0]).speed(0.1).range(-1.0..=1.0));
                        ui.label("Y:");
                        ui.add(egui::DragValue::new(&mut self.transform.translation_mm[1]).speed(0.1).range(-1.0..=1.0));
                        ui.label("Z:");
                        ui.add(egui::DragValue::new(&mut self.transform.translation_mm[2]).speed(0.1).range(-1.0..=1.0));
                    });
                }
                PrimitiveKind::ArcSurface => {
                    ui.horizontal(|ui| {
                        ui.label("Distance:");
                        ui.add(egui::DragValue::new(&mut self.parameters_mm[0]).speed(0.1).suffix(" mm").range(0.01..=10000.0));
                    });
                    ui.horizontal(|ui| {
                        ui.label("Dir X:");
                        ui.add(egui::DragValue::new(&mut self.transform.translation_mm[0]).speed(0.1).range(-1.0..=1.0));
                        ui.label("Y:");
                        ui.add(egui::DragValue::new(&mut self.transform.translation_mm[1]).speed(0.1).range(-1.0..=1.0));
                        ui.label("Z:");
                        ui.add(egui::DragValue::new(&mut self.transform.translation_mm[2]).speed(0.1).range(-1.0..=1.0));
                    });
                }
                PrimitiveKind::ExtrudedCircle => {
                    ui.horizontal(|ui| {
                        ui.label("Height:");
                        ui.add(egui::DragValue::new(&mut self.parameters_mm[0]).speed(0.1).suffix(" mm").range(0.01..=10000.0));
                    });
                    ui.horizontal(|ui| {
                        ui.label("Dir X:");
                        ui.add(egui::DragValue::new(&mut self.transform.translation_mm[0]).speed(0.1).range(-1.0..=1.0));
                        ui.label("Y:");
                        ui.add(egui::DragValue::new(&mut self.transform.translation_mm[1]).speed(0.1).range(-1.0..=1.0));
                        ui.label("Z:");
                        ui.add(egui::DragValue::new(&mut self.transform.translation_mm[2]).speed(0.1).range(-1.0..=1.0));
                    });
                }
                PrimitiveKind::ExtrudedEllipse => {
                    ui.horizontal(|ui| {
                        ui.label("Height:");
                        ui.add(egui::DragValue::new(&mut self.parameters_mm[0]).speed(0.1).suffix(" mm").range(0.01..=10000.0));
                    });
                    ui.horizontal(|ui| {
                        ui.label("Dir X:");
                        ui.add(egui::DragValue::new(&mut self.transform.translation_mm[0]).speed(0.1).range(-1.0..=1.0));
                        ui.label("Y:");
                        ui.add(egui::DragValue::new(&mut self.transform.translation_mm[1]).speed(0.1).range(-1.0..=1.0));
                        ui.label("Z:");
                        ui.add(egui::DragValue::new(&mut self.transform.translation_mm[2]).speed(0.1).range(-1.0..=1.0));
                    });
                }
                PrimitiveKind::PlanarCircleSurface => {
                    ui.label("Requires a circle curve in scene.");
                }
                PrimitiveKind::PlanarEllipseSurface => {
                    ui.label("Requires an ellipse curve in scene.");
                }
                PrimitiveKind::RevolvedSurface => {
                    ui.horizontal(|ui| {
                        ui.label("Angle:");
                        ui.add(egui::DragValue::new(&mut self.revolution_angle_deg).speed(1.0).suffix("°").range(1.0..=360.0));
                    });
                    ui.label("Requires open curve/profile in scene.");
                }
                PrimitiveKind::RevolvedBezierSurface => {
                    ui.horizontal(|ui| {
                        ui.label("Angle:");
                        ui.add(egui::DragValue::new(&mut self.revolution_angle_deg).speed(1.0).suffix("°").range(1.0..=360.0));
                    });
                    ui.label("Requires Bezier curve in scene.");
                }
                PrimitiveKind::ExtrudedPolygon => {
                    ui.horizontal(|ui| {
                        ui.label("Height:");
                        ui.add(egui::DragValue::new(&mut self.parameters_mm[0]).speed(0.1).suffix(" mm").range(0.01..=10000.0));
                    });
                    ui.horizontal(|ui| {
                        ui.label("Dir X:");
                        ui.add(egui::DragValue::new(&mut self.transform.translation_mm[0]).speed(0.1).range(-1.0..=1.0));
                        ui.label("Y:");
                        ui.add(egui::DragValue::new(&mut self.transform.translation_mm[1]).speed(0.1).range(-1.0..=1.0));
                        ui.label("Z:");
                        ui.add(egui::DragValue::new(&mut self.transform.translation_mm[2]).speed(0.1).range(-1.0..=1.0));
                    });
                }
                _ => {
                    ui.label("Select this tool to see options.");
                }
            }

            // Snapping shortcuts reminder
            ui.add_space(8.0);
            ui.separator();
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Snaps:").small().color(MATRIX_TEXT_DIM));
            });
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("F3").small().strong().color(MATRIX_GREEN)).on_hover_text("Endpoint");
                ui.label(egui::RichText::new("Endpoint").small().color(MATRIX_TEXT_DIM));
                ui.label(egui::RichText::new("F4").small().strong().color(MATRIX_GREEN)).on_hover_text("Midpoint / Edge");
                ui.label(egui::RichText::new("Mid/Edge").small().color(MATRIX_TEXT_DIM));
                ui.label(egui::RichText::new("F5").small().strong().color(MATRIX_GREEN)).on_hover_text("Center");
                ui.label(egui::RichText::new("Center").small().color(MATRIX_TEXT_DIM));
                ui.label(egui::RichText::new("F9").small().strong().color(MATRIX_GREEN)).on_hover_text("Grid");
                ui.label(egui::RichText::new("Grid").small().color(MATRIX_TEXT_DIM));
            });
        });
    }

    fn show_properties(&mut self, ui: &mut egui::Ui, panel_width: f32, panel_height: f32) {
        let mut requested_selection = None;
        let mut requested_object_rename = None;
        let mut requested_save_project = false;
        let mut requested_save_project_as = false;
        let mut requested_delete = None;
        let mut requested_delete_selection = false;
        let mut create_layer_requested = false;
        let mut requested_active_layer = self.active_layer_id;
        let mut requested_layer_visibility = Vec::new();
        let mut requested_layer_locks = Vec::new();
        let mut requested_layer_rename = None;
        let mut requested_layer_delete = None;
        let mut requested_layer_selection = None;
        let mut requested_select_by_type = false;
        let mut requested_select_similar = false;
        let mut requested_group_selection = false;
        let mut requested_ungroup_selection = false;
        let mut requested_hide_selection = false;
        let mut requested_show_hidden = false;
        let mut requested_object_visibility = Vec::new();
        let mut requested_object_locks = Vec::new();
        let mut layer_name_drafts = self.layer_name_drafts.clone();
        let mut object_name_drafts = self.object_name_drafts.clone();
        let mut assign_selection_requested = false;
        egui::Frame::new()
            .fill(CARD)
            .stroke(Stroke::new(1.0, EDGE))
            .corner_radius(egui::CornerRadius::same(10))
            .inner_margin(12)
            .show(ui, |ui| {
                ui.set_min_size(Vec2::new(
                    (panel_width - 24.0).max(100.0),
                    (panel_height - 24.0).max(100.0),
                ));
                egui::ScrollArea::vertical()
                    .id_salt("editor-properties-panel")
                    .auto_shrink([false, false])
                    .max_height((panel_height - 24.0).max(120.0))
                    .show(ui, |ui| {
                ui.collapsing(format!("Layers · {}", self.scene_layers.len()), |ui| {
                    ui.horizontal(|ui| {
                        if ui.small_button("+ New layer").clicked() {
                            create_layer_requested = true;
                        }
                        if ui.add_enabled(!self.selected_object_ids.is_empty(), egui::Button::new("Assign selection")).clicked() {
                            assign_selection_requested = true;
                        }
                    });
                    for layer in &self.scene_layers {
                        ui.horizontal(|ui| {
                            ui.colored_label(
                                Color32::from_rgb(layer.color_rgb[0], layer.color_rgb[1], layer.color_rgb[2]),
                                "●",
                            );
                            ui.radio_value(&mut requested_active_layer, layer.id, "");
                            let name_draft = layer_name_drafts
                                .entry(layer.id)
                                .or_insert_with(|| layer.name.clone());
                            let name_response = ui.add(
                                egui::TextEdit::singleline(name_draft)
                                    .desired_width(100.0)
                                    .hint_text("Layer name"),
                            );
                            if name_response.lost_focus() && *name_draft != layer.name {
                                requested_layer_rename = Some((layer.id, name_draft.clone()));
                            }
                            let has_selectable_objects = self.scene_objects.iter().any(|item| {
                                item.data.layer_id == layer.id
                                    && item.is_selectable()
                            });
                            if ui
                                .add_enabled(
                                    has_selectable_objects,
                                    egui::Button::new("All").small(),
                                )
                                .on_hover_text("Select all visible, unlocked objects on this layer")
                                .clicked()
                            {
                                requested_layer_selection = Some(layer.id);
                            }
                            let layer_is_empty = !self
                                .scene_objects
                                .iter()
                                .any(|item| item.data.layer_id == layer.id);
                            if ui
                                .add_enabled(
                                    layer.id != DEFAULT_SCENE_LAYER_ID && layer_is_empty,
                                    egui::Button::new("×").small(),
                                )
                                .on_hover_text(if layer.id == DEFAULT_SCENE_LAYER_ID {
                                    "The Default layer cannot be deleted"
                                } else if layer_is_empty {
                                    "Delete empty layer"
                                } else {
                                    "Move or delete this layer's objects first"
                                })
                                .clicked()
                            {
                                requested_layer_delete = Some(layer.id);
                            }
                            if ui.small_button(if layer.visible { "◉" } else { "○" })
                                .on_hover_text(if layer.visible { "Hide layer" } else { "Show layer" })
                                .clicked()
                            {
                                requested_layer_visibility.push(layer.id);
                            }
                            if ui.small_button(if layer.locked { "🔒" } else { "🔓" })
                                .on_hover_text(if layer.locked { "Unlock layer" } else { "Lock layer" })
                                .clicked()
                            {
                                requested_layer_locks.push(layer.id);
                            }
                        });
                    }
                    ui.label(egui::RichText::new("Edit a name and press Enter or click away to save. Select a radio button to make that layer active for new objects.").small().color(Color32::GRAY));
                });
                ui.separator();
                ui.heading(format!(
                    "Objects · {} · {} selected",
                    self.scene_objects.len(),
                    self.selected_object_ids.len()
                ));
                ui.label(
                    egui::RichText::new("Click or drag a box · Shift/Ctrl adds to selection")
                        .small()
                        .color(Color32::GRAY),
                );
                ui.horizontal(|ui| {
                    let has_selected_object = self.selected_object_id.is_some();
                    if ui
                        .add_enabled(has_selected_object, egui::Button::new("Select type"))
                        .on_hover_text("Select every visible, unlocked object made with the same tool")
                        .clicked()
                    {
                        requested_select_by_type = true;
                    }
                    if ui
                        .add_enabled(has_selected_object, egui::Button::new("Select similar"))
                        .on_hover_text("Select objects with the same saved feature settings, ignoring placement")
                        .clicked()
                    {
                        requested_select_similar = true;
                    }
                });
                ui.horizontal(|ui| {
                    let selected_items: Vec<_> = self
                        .scene_objects
                        .iter()
                        .filter(|item| {
                            self.selected_object_ids.contains(&item.data.id)
                                && item.is_selectable()
                        })
                        .collect();
                    let can_group = selected_items.len() >= 2
                        && selected_items
                            .iter()
                            .all(|item| item.data.group_id.is_none());
                    let can_ungroup = selected_items
                        .iter()
                        .any(|item| item.data.group_id.is_some());
                    if ui
                        .add_enabled(can_group, egui::Button::new("Group"))
                        .on_hover_text("Keep the selected objects together")
                        .clicked()
                    {
                        requested_group_selection = true;
                    }
                    if ui
                        .add_enabled(can_ungroup, egui::Button::new("Ungroup"))
                        .on_hover_text("Remove grouping from the selected group")
                        .clicked()
                    {
                        requested_ungroup_selection = true;
                    }
                    if ui
                        .add_enabled(
                            !selected_items.is_empty(),
                            egui::Button::new("Delete selected"),
                        )
                        .on_hover_text(
                            "Delete selected editable objects; hidden or locked objects stay in the scene",
                        )
                        .clicked()
                    {
                        requested_delete_selection = true;
                    }
                });
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !self.selected_object_ids.is_empty(),
                            egui::Button::new("Hide"),
                        )
                        .on_hover_text("Hide the current selection")
                        .clicked()
                    {
                        requested_hide_selection = true;
                    }
                    let has_hidden_objects = self
                        .scene_objects
                        .iter()
                        .any(|item| !item.data.visible);
                    if ui
                        .add_enabled(has_hidden_objects, egui::Button::new("Show hidden"))
                        .on_hover_text("Show all objects hidden individually")
                        .clicked()
                    {
                        requested_show_hidden = true;
                    }
                });
                if self.scene_objects.is_empty() {
                    ui.label(egui::RichText::new("No objects yet · choose a tool and click Place").small().color(Color32::GRAY));
                } else {
                    for item in &self.scene_objects {
                        let id = item.data.id;
                        let layer_name = self
                            .scene_layers
                            .iter()
                            .find(|layer| layer.id == item.data.layer_id)
                            .map(|layer| layer.name.as_str())
                            .unwrap_or("Missing layer");
                        ui.horizontal(|ui| {
                            ui.colored_label(
                                Color32::from_rgb(
                                    item.layer_color_rgb[0],
                                    item.layer_color_rgb[1],
                                    item.layer_color_rgb[2],
                                ),
                                "●",
                            );
                            let label = format!(
                                "{} · {} · {} · {id}{}{}",
                                item.data.name.as_str(),
                                item.data.model.kind.display_name(),
                                layer_name,
                                item.data.group_id.map_or_else(String::new, |group_id| {
                                    format!(" · Group {group_id}")
                                }),
                                if item.data.locked {
                                    " · Object locked"
                                } else if item.layer_locked {
                                    " · Layer locked"
                                } else {
                                    ""
                                }
                            );
                            let response = if item.is_selectable() {
                                ui.selectable_label(
                                    self.selected_object_ids.contains(&id),
                                    label,
                                )
                            } else {
                                ui.label(egui::RichText::new(label).color(Color32::GRAY))
                            };
                            if response.clicked() {
                                requested_selection =
                                    Some((id, ui.input(|input| input.modifiers.command)));
                            }
                            if ui
                                .small_button(if item.data.locked { "🔒" } else { "🔓" })
                                .on_hover_text(if item.data.locked {
                                    "Unlock this object"
                                } else {
                                    "Lock this object"
                                })
                                .clicked()
                            {
                                requested_object_locks.push((id, !item.data.locked));
                            }
                            if ui
                                .small_button(if item.data.visible { "◉" } else { "○" })
                                .on_hover_text(if item.data.visible {
                                    "Hide this object"
                                } else {
                                    "Show this object"
                                })
                                .clicked()
                            {
                                requested_object_visibility.push((id, !item.data.visible));
                            }
                            if ui
                                .add_enabled(
                                    !item.layer_locked && !item.data.locked,
                                    egui::Button::new("×").small(),
                                )
                                .on_hover_text(if item.layer_locked || item.data.locked {
                                    "Unlock this object and its layer to delete it"
                                } else {
                                    "Delete this object"
                                })
                                .clicked()
                            {
                                requested_delete = Some(id);
                            }
                        });
                    }
                }
                ui.separator();
                ui.heading("Properties");
                ui.label(egui::RichText::new(self.kind.display_name()).color(ACCENT));
                if let Some(id) = self.selected_object_id {
                    if let Some(item) = self.scene_objects.iter().find(|item| item.data.id == id) {
                        let current_name = item.data.name.as_str().to_owned();
                        let name_draft = object_name_drafts
                            .entry(id)
                            .or_insert_with(|| current_name.clone());
                        ui.horizontal(|ui| {
                            ui.label("Object name");
                            let response = ui.add(
                                egui::TextEdit::singleline(name_draft)
                                    .desired_width(150.0)
                                    .hint_text("Part name"),
                            );
                            if (response.lost_focus()
                                || (response.has_focus()
                                    && ui.input(|input| input.key_pressed(egui::Key::Enter))))
                                && *name_draft != current_name
                            {
                                requested_object_rename = Some((id, name_draft.clone()));
                            }
                        });
                    }
                }
                if !self.kind.parameter_names().is_empty() {
                    ui.label(
                        egui::RichText::new("Dimensions · mm")
                            .small()
                            .color(Color32::GRAY),
                    );
                }
                ui.add_space(6.0);
                let mut changed = false;
                let mut next_profile_stage = None;
                let mut closed_profile_from_path = None;
                if matches!(
                    self.kind,
                    PrimitiveKind::RevolvedSurface | PrimitiveKind::RevolvedBezierSurface
                ) {
                    ui.label(egui::RichText::new("Surface of revolution").strong());
                    changed |= angle_field(
                        ui,
                        "Turn angle",
                        &mut self.revolution_angle_deg,
                        1.0..=360.0,
                    );
                    ui.label(
                        egui::RichText::new("Use 360° for a full turn.")
                            .small()
                            .color(Color32::GRAY),
                    );
                }
                for index in 0..self.kind.parameter_names().len() {
                    changed |= dimension_field(
                        ui,
                        self.kind.parameter_labels()[index],
                        &mut self.parameters_mm[index],
                    );
                }
                if self.kind.uses_vector_extrusion() {
                    ui.add_space(8.0);
                    ui.separator();
                    ui.label(egui::RichText::new("Extrusion direction · XYZ").strong());
                    ui.label(
                        egui::RichText::new("The height is the travel distance along this direction.")
                            .small()
                            .color(Color32::GRAY),
                    );
                    for (axis, component) in ["X", "Y", "Z"]
                        .into_iter()
                        .zip(self.extrusion_direction.iter_mut())
                    {
                        changed |= ui
                            .add(
                                egui::DragValue::new(component)
                                    .speed(0.05)
                                    .range(-10_000_000.0..=10_000_000.0)
                                    .prefix(format!("{axis} ")),
                            )
                            .changed();
                    }
                }
                let mut arc_changed = false;
                if self.kind.uses_arc() {
                    ui.add_space(8.0);
                    ui.separator();
                    ui.label(
                        egui::RichText::new(if self.kind == PrimitiveKind::ArcCurve {
                            "Open arc · XY mm"
                        } else {
                            "Arc surface source · XY mm"
                        })
                        .strong(),
                    );
                    ui.label(
                        egui::RichText::new("Set the counter-clockwise start and sweep angles.")
                            .small()
                            .color(Color32::GRAY),
                    );
                    arc_changed |= angle_field(
                        ui,
                        "Start angle",
                        &mut self.arc.start_angle_deg,
                        -360.0..=360.0,
                    );
                    arc_changed |= angle_field(
                        ui,
                        "Sweep angle",
                        &mut self.arc.sweep_angle_deg,
                        0.1..=359.9,
                    );
                    if self.kind == PrimitiveKind::ArcCurve
                        && ui.button("Extrude curve to surface →").clicked()
                    {
                        next_profile_stage = Some(PrimitiveKind::ArcSurface);
                    }
                }
                changed |= arc_changed;
                let mut line_changed = false;
                if self.kind.uses_line() {
                    ui.add_space(8.0);
                    ui.separator();
                    ui.label(egui::RichText::new("Line endpoints · XY mm").strong());
                    for (label, point) in [
                        ("Start", &mut self.line.start_mm),
                        ("End", &mut self.line.end_mm),
                    ] {
                        for (axis, coordinate) in ["X", "Y"].into_iter().zip(point.iter_mut()) {
                            line_changed |= dimension_field(
                                ui,
                                &format!("{label} {axis}"),
                                coordinate,
                            );
                        }
                    }
                    if self.kind == PrimitiveKind::LineCurve
                        && ui.button("Reverse direction").clicked()
                    {
                        std::mem::swap(&mut self.line.start_mm, &mut self.line.end_mm);
                        line_changed = true;
                    }
                    if self.kind == PrimitiveKind::LineCurve
                        && ui.button("Extrude curve to surface →").clicked()
                    {
                        next_profile_stage = Some(PrimitiveKind::LineSurface);
                    }
                }
                changed |= line_changed;
                let mut open_polyline_changed = false;
                if self.kind.uses_open_polyline() {
                    let is_bezier = matches!(
                        self.kind,
                        PrimitiveKind::BezierCurve
                            | PrimitiveKind::BezierSurface
                            | PrimitiveKind::RevolvedBezierSurface
                    );
                    ui.add_space(8.0);
                    ui.separator();
                    ui.label(egui::RichText::new(if is_bezier { "Bezier control points · XY mm" } else { "Open path · XY mm" }).strong());
                    ui.label(
                        egui::RichText::new(if is_bezier {
                            "P1 and P4 are endpoints; P2 and P3 shape the curve."
                        } else {
                            "Edit the path in order; the last point stays open."
                        })
                            .small()
                            .color(Color32::GRAY),
                    );
                    if self.kind == PrimitiveKind::OpenPolylineCurve
                        && ui.button("Reverse direction").clicked()
                    {
                        self.open_polyline.reverse();
                        open_polyline_changed = true;
                    }
                    if self.kind == PrimitiveKind::OpenPolylineCurve
                        && ui.button("Close path →").clicked()
                    {
                        match super::closed_profile_from_open(self.open_polyline) {
                            Ok(profile) => {
                                closed_profile_from_path = Some(profile);
                                next_profile_stage = Some(PrimitiveKind::PolylineCurve);
                            }
                            Err(error) => self.set_status(error.to_string(), true),
                        }
                    }
                    let mut remove_vertex = None;
                    for index in 0..usize::from(self.open_polyline.point_count) {
                        let mut point = self.open_polyline.points_mm[index];
                        ui.horizontal(|ui| {
                            ui.label(format!("P{}", index + 1));
                            for (axis, coordinate) in ["X", "Y"].into_iter().zip(point.iter_mut()) {
                                ui.label(axis);
                                open_polyline_changed |= ui
                                    .add(egui::DragValue::new(coordinate).speed(0.1).suffix(" mm"))
                                    .changed();
                            }
                            if !is_bezier && ui.small_button("×").clicked() {
                                remove_vertex = Some(index);
                            }
                        });
                        if point != self.open_polyline.points_mm[index] {
                            self.open_polyline.set_point_unchecked(index, point);
                        }
                    }
                    if let Some(index) = remove_vertex {
                        match self.open_polyline.remove_point(index) {
                            Ok(()) => open_polyline_changed = true,
                            Err(error) => self.set_status(error.to_string(), true),
                        }
                    }
                    if !is_bezier && ui.button("Add point to path").clicked() {
                        match self.open_polyline.add_point() {
                            Ok(()) => open_polyline_changed = true,
                            Err(error) => self.set_status(error.to_string(), true),
                        }
                    }
                    if self.kind == PrimitiveKind::OpenPolylineCurve
                        && ui.button("Extrude curve to surface →").clicked()
                    {
                        next_profile_stage = Some(PrimitiveKind::OpenPolylineSurface);
                    }
                    if self.kind == PrimitiveKind::BezierCurve
                        && ui.button("Extrude curve to surface →").clicked()
                    {
                        next_profile_stage = Some(PrimitiveKind::BezierSurface);
                    }
                    if self.kind == PrimitiveKind::BezierCurve {
                        let positive_radius_profile = self
                            .open_polyline
                            .points()
                            .iter()
                            .all(|point| point[0] > 1e-9);
                        if ui
                            .add_enabled(
                                positive_radius_profile,
                                egui::Button::new("Revolve curve into surface →"),
                            )
                            .on_hover_text(
                                "Every Bezier control point must stay at positive X radius from the Y axis.",
                            )
                            .clicked()
                        {
                            next_profile_stage = Some(PrimitiveKind::RevolvedBezierSurface);
                        }
                    }
                    if self.kind == PrimitiveKind::OpenPolylineCurve {
                        let positive_radius_profile = self
                            .open_polyline
                            .points()
                            .iter()
                            .all(|point| point[0] > 1e-9);
                        if ui
                            .add_enabled(
                                positive_radius_profile,
                                egui::Button::new("Revolve curve into surface →"),
                            )
                            .on_hover_text("All profile points must be at positive X radius from the Y axis.")
                            .clicked()
                        {
                            next_profile_stage = Some(PrimitiveKind::RevolvedSurface);
                        }
                    }
                    if matches!(
                        self.kind,
                        PrimitiveKind::RevolvedSurface | PrimitiveKind::RevolvedBezierSurface
                    ) {
                        ui.label(
                            egui::RichText::new(
                                "Every profile point must stay at positive X radius from the Y axis.",
                            )
                            .small()
                            .color(Color32::GRAY),
                        );
                    }
                }
                changed |= open_polyline_changed;
                if self.kind == PrimitiveKind::Torus {
                    ui.label(
                        egui::RichText::new("Major radius must exceed tube radius.")
                            .small()
                            .color(Color32::GRAY),
                    );
                } else if self.kind == PrimitiveKind::TruncatedCone {
                    ui.label(
                        egui::RichText::new("Top and base radii must differ.")
                            .small()
                            .color(Color32::GRAY),
                    );
                } else if self.kind == PrimitiveKind::Pipe {
                    ui.label(
                        egui::RichText::new("Inner radius must be smaller than outer radius.")
                            .small()
                            .color(Color32::GRAY),
                    );
                } else if self.kind == PrimitiveKind::RoundBrilliant {
                    ui.label(
                        egui::RichText::new("Table diameter must be smaller than the girdle.")
                            .small()
                            .color(Color32::GRAY),
                    );
                }
                let mut profile_changed = false;
                if self.kind.uses_profile() || self.kind.is_circle_stage() {
                    ui.add_space(8.0);
                    ui.separator();
                    let (profile_title, profile_description) = match self.kind {
                        PrimitiveKind::PolylineCurve => (
                            "Closed curve · XY mm",
                            "Draw the outline with editable straight segments.",
                        ),
                        PrimitiveKind::PlanarSurface => (
                            "Surface boundary · XY mm",
                            "The OCCT planar face follows this closed curve.",
                        ),
                        PrimitiveKind::RevolvedSolid => (
                            "Revolve section · XY mm",
                            "X is the radius; the profile turns 360° around the Y axis.",
                        ),
                        PrimitiveKind::CircleCurve => (
                            "Circle · XY mm",
                            "A true analytic circle that can become a disk or cylinder.",
                        ),
                        PrimitiveKind::PlanarCircleSurface => (
                            "Circle surface · XY mm",
                            "The OCCT planar face follows this circular boundary.",
                        ),
                        PrimitiveKind::EllipseCurve => (
                            "Ellipse · XY mm",
                            "An exact analytic ellipse that can become a face or solid.",
                        ),
                        PrimitiveKind::PlanarEllipseSurface => (
                            "Ellipse surface · XY mm",
                            "The OCCT planar face follows this elliptical boundary.",
                        ),
                        PrimitiveKind::ExtrudedCircle => (
                            "Cylinder · XY mm",
                            "The cylinder is extruded from this exact circular profile.",
                        ),
                        PrimitiveKind::ExtrudedEllipse => (
                            "Elliptical prism · XY mm",
                            "Extruded along +Z from the exact saved ellipse radii.",
                        ),
                        _ => (
                            "Solid profile · XY mm",
                            "Extrude the closed profile along +Z.",
                        ),
                    };
                    ui.label(egui::RichText::new(profile_title).strong());
                    ui.label(
                        egui::RichText::new(profile_description)
                            .small()
                            .color(Color32::GRAY),
                    );
                    if self.kind == PrimitiveKind::PolylineCurve
                        && ui.button("Reverse direction").clicked()
                    {
                        let reversed = self.profile.points().iter().rev().copied().collect::<Vec<_>>();
                        match PolygonProfile::from_points(&reversed) {
                            Ok(profile) => {
                                self.profile = profile;
                                profile_changed = true;
                            }
                            Err(error) => self.set_status(error.to_string(), true),
                        }
                    }
                    let revolve_profile_valid = self
                        .profile
                        .points()
                        .iter()
                        .all(|point| point[0] > 1e-9);
                    if self.kind == PrimitiveKind::PolylineCurve {
                        ui.horizontal(|ui| {
                            if ui.button("Create planar surface →").clicked() {
                                next_profile_stage = Some(PrimitiveKind::PlanarSurface);
                            }
                            if ui
                                .add_enabled(
                                    revolve_profile_valid,
                                    egui::Button::new("Revolve to solid →"),
                                )
                                .on_hover_text("Build a revolve section that stays outside the Y axis first.")
                                .clicked()
                            {
                                next_profile_stage = Some(PrimitiveKind::RevolvedSolid);
                            }
                        });
                    } else if self.kind == PrimitiveKind::CircleCurve
                        && ui.button("Create planar disk →").clicked()
                    {
                        next_profile_stage = Some(PrimitiveKind::PlanarCircleSurface);
                    } else if self.kind == PrimitiveKind::EllipseCurve
                        && ui.button("Create planar ellipse →").clicked()
                    {
                        next_profile_stage = Some(PrimitiveKind::PlanarEllipseSurface);
                    } else if self.kind == PrimitiveKind::PlanarSurface {
                        ui.horizontal(|ui| {
                            if ui.button("Extrude to solid →").clicked() {
                                next_profile_stage = Some(PrimitiveKind::ExtrudedPolygon);
                            }
                            if ui
                                .add_enabled(
                                    revolve_profile_valid,
                                    egui::Button::new("Revolve to solid →"),
                                )
                                .on_hover_text("Build a revolve section that stays outside the Y axis first.")
                                .clicked()
                            {
                                next_profile_stage = Some(PrimitiveKind::RevolvedSolid);
                            }
                        });
                    } else if self.kind == PrimitiveKind::PlanarCircleSurface
                        && ui.button("Extrude to cylinder →").clicked()
                    {
                        next_profile_stage = Some(PrimitiveKind::ExtrudedCircle);
                    } else if self.kind == PrimitiveKind::PlanarEllipseSurface
                        && ui.button("Extrude to solid →").clicked()
                    {
                        next_profile_stage = Some(PrimitiveKind::ExtrudedEllipse);
                    }
                    if self.kind.uses_profile() {
                    if self.kind != PrimitiveKind::RevolvedSolid {
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new("Profile constructors").strong());
                    ui.horizontal(|ui| {
                        ui.label("Rectangle");
                        for (axis, value) in ["W", "H"].into_iter().zip(self.profile_rectangle_mm.iter_mut()) {
                            ui.add(egui::DragValue::new(value).speed(0.1).range(0.1..=100_000.0).prefix(format!("{axis} ")).suffix(" mm"));
                        }
                    });
                    if ui.button("Create rectangle profile").clicked() {
                        match super::rectangle_profile(self.profile_rectangle_mm[0], self.profile_rectangle_mm[1]) {
                            Ok(profile) => {
                                self.profile = profile;
                                profile_changed = true;
                            }
                            Err(error) => self.set_status(error.to_string(), true),
                        }
                    }
                    ui.horizontal(|ui| {
                        ui.label("Regular polygon");
                        ui.add(egui::DragValue::new(&mut self.profile_polygon_sides).range(3..=64).prefix("Sides "));
                        ui.add(egui::DragValue::new(&mut self.profile_polygon_radius_mm).speed(0.1).range(0.1..=10_000.0).prefix("Radius ").suffix(" mm"));
                    });
                    if ui.button("Create regular polygon profile").clicked() {
                        match super::regular_polygon_profile(self.profile_polygon_sides, self.profile_polygon_radius_mm) {
                            Ok(profile) => {
                                self.profile = profile;
                                profile_changed = true;
                            }
                            Err(error) => self.set_status(error.to_string(), true),
                        }
                    }
                    }
                    ui.horizontal(|ui| {
                        ui.label("Lathe section");
                        for (label, value) in [
                            ("Inner", &mut self.revolve_inner_radius_mm),
                            ("Outer", &mut self.revolve_outer_radius_mm),
                            ("Height", &mut self.revolve_height_mm),
                        ] {
                            ui.add(
                                egui::DragValue::new(value)
                                    .speed(0.1)
                                    .range(0.1..=10_000.0)
                                    .prefix(format!("{label} "))
                                    .suffix(" mm"),
                            );
                        }
                    });
                    if ui.button("Build revolve section").clicked() {
                        match super::revolved_profile(
                            self.revolve_inner_radius_mm,
                            self.revolve_outer_radius_mm,
                            self.revolve_height_mm,
                        ) {
                            Ok(profile) => {
                                self.profile = profile;
                                profile_changed = true;
                            }
                            Err(error) => self.set_status(error.to_string(), true),
                        }
                    }
                        let mut remove_vertex = None;
                        for index in 0..usize::from(self.profile.point_count) {
                            let mut point = self.profile.points_mm[index];
                            ui.horizontal(|ui| {
                                ui.label(format!("P{}", index + 1));
                                let x_changed = ui
                                    .add(egui::DragValue::new(&mut point[0]).speed(0.1).suffix(" mm"))
                                    .changed();
                                let y_changed = ui
                                    .add(egui::DragValue::new(&mut point[1]).speed(0.1).suffix(" mm"))
                                    .changed();
                                if x_changed || y_changed {
                                    self.profile.set_point_unchecked(index, point);
                                    profile_changed = true;
                                }
                                if ui.small_button("×").clicked() {
                                    remove_vertex = Some(index);
                                }
                            });
                        }
                        if let Some(index) = remove_vertex {
                            match self.profile.remove_vertex(index) {
                                Ok(()) => profile_changed = true,
                                Err(error) => self.set_status(error.to_string(), true),
                            }
                        }
                        if ui
                            .button("Add vertex at longest edge")
                            .on_hover_text("Adds a new profile point halfway along the longest edge.")
                            .clicked()
                        {
                            match self.profile.add_vertex() {
                                Ok(()) => profile_changed = true,
                                Err(error) => self.set_status(error.to_string(), true),
                            }
                        }
                    }
                }
                changed |= profile_changed;
                if changed {
                    self.analysis = None;
                    self.preview_mesh = None;
                    self.set_status(if profile_changed {
                        "Profile changed. Regenerate to validate the curve, surface, or solid."
                    } else if arc_changed {
                        "Arc angles changed. Regenerate to validate the curve or surface."
                    } else if line_changed {
                        "Line endpoints changed. Regenerate to validate the curve."
                    } else if open_polyline_changed {
                        "Open path changed. Regenerate to validate the curve or surface."
                    } else {
                        "Dimensions changed. Regenerate to validate the feature."
                    }, false);
                }
                if let Some(next_kind) = next_profile_stage {
                    let circle_radius = self.parameters_mm[0];
                    let ellipse_radii = [self.parameters_mm[0], self.parameters_mm[1]];
                    let arc_radius = self.parameters_mm[0];
                    self.kind = next_kind;
                    self.parameters_mm = next_kind.defaults();
                    if next_kind == PrimitiveKind::PolylineCurve {
                        if let Some(profile) = closed_profile_from_path {
                            self.profile = profile;
                        }
                    }
                    if next_kind.is_circle_stage() {
                        self.parameters_mm[0] = circle_radius;
                    }
                    if next_kind.is_ellipse_stage() {
                        self.parameters_mm[0] = ellipse_radii[0];
                        self.parameters_mm[1] = ellipse_radii[1];
                    }
                    if next_kind == PrimitiveKind::ArcSurface {
                        self.parameters_mm[0] = arc_radius;
                    }
                    self.analysis = None;
                    self.preview_mesh = None;
                    self.set_status(
                        format!("{} created from the saved profile. Regenerate to validate it.", next_kind.display_name()),
                        false,
                    );
                }
                let mut transform_changed = false;
                egui::CollapsingHeader::new("Transform")
                    .default_open(true)
                    .show(ui, |ui| {
                        ui.label(
                            egui::RichText::new("Placement in millimetres and degrees")
                                .small()
                                .color(Color32::GRAY),
                        );
                        for (index, axis) in ["X", "Y", "Z"].into_iter().enumerate() {
                            transform_changed |= transform_field(
                                ui,
                                &format!("Move {axis}"),
                                &mut self.transform.translation_mm[index],
                                "mm",
                                0.1,
                            );
                        }
                        for (index, axis) in ["X", "Y", "Z"].into_iter().enumerate() {
                            transform_changed |= transform_field(
                                ui,
                                &format!("Rotate {axis}"),
                                &mut self.transform.rotation_deg[index],
                                "°",
                                1.0,
                            );
                        }
                        transform_changed |= transform_field(
                            ui,
                            "Uniform scale",
                            &mut self.transform.uniform_scale,
                            "×",
                            0.01,
                        );
                        ui.label(
                            egui::RichText::new("Mirror at world origin")
                                .small()
                                .color(Color32::GRAY),
                        );
                        ui.horizontal_wrapped(|ui| {
                            for (index, plane) in ["YZ · X=0", "XZ · Y=0", "XY · Z=0"]
                                .into_iter()
                                .enumerate()
                            {
                                transform_changed |= ui
                                    .checkbox(&mut self.transform.mirror_axes[index], plane)
                                    .changed();
                            }
                        });
                    });
                if transform_changed {
                    self.analysis = None;
                    self.preview_mesh = None;
                    self.set_status(
                        "Transform changed. Regenerate to validate the solid and update measurements.",
                        false,
                    );
                }
                if self.kind.is_solid() {
                let mut boolean_changed = false;
                egui::CollapsingHeader::new("Boolean tools")
                    .default_open(self.boolean_enabled)
                    .show(ui, |ui| {
                        boolean_changed |= ui
                            .checkbox(&mut self.boolean_enabled, "Combine with a tool solid")
                            .changed();
                        if self.boolean_enabled {
                            let operation_name = match self.boolean_operation {
                                BooleanOperation::Union => "Union",
                                BooleanOperation::Difference => "Difference",
                                BooleanOperation::Intersection => "Intersection",
                            };
                            egui::ComboBox::from_id_salt("boolean-operation")
                                .selected_text(operation_name)
                                .show_ui(ui, |ui| {
                                    for (operation, name) in [
                                        (BooleanOperation::Union, "Union"),
                                        (BooleanOperation::Difference, "Difference"),
                                        (BooleanOperation::Intersection, "Intersection"),
                                    ] {
                                        boolean_changed |= ui
                                            .selectable_value(
                                                &mut self.boolean_operation,
                                                operation,
                                                name,
                                            )
                                            .changed();
                                    }
                                });
                            egui::ComboBox::from_id_salt("boolean-tool-type")
                                .selected_text(self.tool_kind.display_name())
                                .show_ui(ui, |ui| {
                                    for tool_kind in [
                                        PrimitiveKind::Box,
                                        PrimitiveKind::Cylinder,
                                        PrimitiveKind::Cone,
                                        PrimitiveKind::TruncatedCone,
                                        PrimitiveKind::Ellipsoid,
                                        PrimitiveKind::Pipe,
                                        PrimitiveKind::Sphere,
                                        PrimitiveKind::Torus,
                                        PrimitiveKind::RingBand,
                                        PrimitiveKind::RoundBrilliant,
                                    ] {
                                        if ui
                                            .selectable_value(
                                                &mut self.tool_kind,
                                                tool_kind,
                                                tool_kind.display_name(),
                                            )
                                            .changed()
                                        {
                                            self.tool_parameters_mm = tool_kind.defaults();
                                            boolean_changed = true;
                                        }
                                    }
                                });
                            for index in 0..self.tool_kind.parameter_names().len() {
                                boolean_changed |= dimension_field(
                                    ui,
                                    self.tool_kind.parameter_labels()[index],
                                    &mut self.tool_parameters_mm[index],
                                );
                            }
                            ui.label(
                                egui::RichText::new("Tool position · mm")
                                    .small()
                                    .color(Color32::GRAY),
                            );
                            for (index, axis) in ["X", "Y", "Z"].into_iter().enumerate() {
                                boolean_changed |= transform_field(
                                    ui,
                                    &format!("Tool {axis}"),
                                    &mut self.tool_transform.translation_mm[index],
                                    "mm",
                                    0.1,
                                );
                            }
                            ui.label(
                                egui::RichText::new("Mirror tool at world origin")
                                    .small()
                                    .color(Color32::GRAY),
                            );
                            ui.horizontal_wrapped(|ui| {
                                for (index, plane) in ["YZ · X=0", "XZ · Y=0", "XY · Z=0"]
                                    .into_iter()
                                    .enumerate()
                                {
                                    boolean_changed |= ui
                                        .checkbox(
                                            &mut self.tool_transform.mirror_axes[index],
                                            plane,
                                        )
                                        .changed();
                                }
                            });
                        }
                    });
                if boolean_changed {
                    self.analysis = None;
                    self.preview_mesh = None;
                    self.set_status(
                        "Boolean inputs changed. Regenerate to calculate the exact result.",
                        false,
                    );
                }
                let mut array_changed = false;
                egui::CollapsingHeader::new("Array tools")
                    .default_open(self.array_enabled)
                    .show(ui, |ui| {
                        array_changed |= ui
                            .checkbox(&mut self.array_enabled, "Repeat finished shape")
                            .changed();
                        if self.array_enabled {
                            egui::ComboBox::from_id_salt("array-mode")
                                .selected_text(match self.array_mode {
                                    PatternMode::Linear => "Linear",
                                    PatternMode::PolarZ => "Circular · Z axis",
                                })
                                .show_ui(ui, |ui| {
                                    array_changed |= ui
                                        .selectable_value(
                                            &mut self.array_mode,
                                            PatternMode::Linear,
                                            "Linear",
                                        )
                                        .changed();
                                    array_changed |= ui
                                        .selectable_value(
                                            &mut self.array_mode,
                                            PatternMode::PolarZ,
                                            "Circular · Z axis",
                                        )
                                        .changed();
                                });
                            array_changed |= ui
                                .horizontal(|ui| {
                                    ui.label("Copies");
                                    ui.add(egui::DragValue::new(&mut self.array_copies).range(2..=64))
                                        .changed()
                                })
                                .inner;
                            match self.array_mode {
                                PatternMode::Linear => {
                                    ui.label(
                                        egui::RichText::new("Step between copies · mm")
                                            .small()
                                            .color(Color32::GRAY),
                                    );
                                    for (index, axis) in ["X", "Y", "Z"].into_iter().enumerate() {
                                        array_changed |= transform_field(
                                            ui,
                                            &format!("Step {axis}"),
                                            &mut self.array_step_mm[index],
                                            "mm",
                                            0.1,
                                        );
                                    }
                                }
                                PatternMode::PolarZ => {
                                    ui.label(
                                        egui::RichText::new("Copies rotate around world origin")
                                            .small()
                                            .color(Color32::GRAY),
                                    );
                                    array_changed |= ui
                                        .horizontal(|ui| {
                                            ui.label("Angle step");
                                            ui.add(
                                                egui::DragValue::new(
                                                    &mut self.array_angle_step_deg,
                                                )
                                                .speed(1.0)
                                                .suffix("°"),
                                            )
                                            .changed()
                                        })
                                        .inner;
                                }
                            }
                        }
                    });
                if array_changed {
                    self.analysis = None;
                    self.preview_mesh = None;
                    self.set_status(
                        "Array inputs changed. Regenerate to calculate exact copies.",
                        false,
                    );
                }
                }
                ui.add_space(12.0);
                ui.separator();
                egui::CollapsingHeader::new("Analysis")
                    .default_open(true)
                    .show(ui, |ui| {
                        let mut density_changed = false;
                        if self.kind.is_solid() {
                        ui.label(
                            egui::RichText::new("Optional density for metal weight estimates")
                                .small()
                                .color(Color32::GRAY),
                        );
                        density_changed = ui
                            .horizontal(|ui| {
                                ui.label("Density");
                                ui.add(
                                    egui::DragValue::new(&mut self.material_density_g_cm3)
                                        .speed(0.01)
                                        .range(0.0..=100.0)
                                        .suffix(" g/cm³"),
                                )
                                .changed()
                            })
                            .inner;
                        }
                        if density_changed {
                            self.set_status(
                                "Material density updated; the weight estimate is refreshed.",
                                false,
                            );
                        }
                        if let Some(analysis) = self.analysis {
                            let bounds = analysis.bounds_mm;
                            ui.label(
                                egui::RichText::new(if analysis.valid {
                                    "OCCT validity: valid"
                                } else {
                                    "OCCT validity: invalid"
                                })
                                .color(if analysis.valid {
                                    MATRIX_GREEN
                                } else {
                                    MATRIX_ERROR
                                }),
                            );
                            match self.kind {
                                kind if kind.is_curve() => {
                                    ui.label(format!("Curve length  {:.3} mm", analysis.length_mm));
                                }
                                kind if kind.is_surface() => {
                                    ui.label(format!("Surface area  {:.3} mm²", analysis.surface_area_mm2));
                                }
                                _ => {
                                    ui.label(format!("Volume  {:.3} mm³", analysis.volume_mm3));
                                    ui.label(format!("Surface area  {:.3} mm²", analysis.surface_area_mm2));
                                    ui.label(format!(
                                        "Center  {:.3}, {:.3}, {:.3} mm",
                                        analysis.center_of_mass_mm[0],
                                        analysis.center_of_mass_mm[1],
                                        analysis.center_of_mass_mm[2],
                                    ));
                                }
                            }
                            ui.label(format!(
                                "Size  {:.3} × {:.3} × {:.3} mm",
                                bounds[3] - bounds[0],
                                bounds[4] - bounds[1],
                                bounds[5] - bounds[2],
                            ));
                            ui.label(format!(
                                "Min  {:.3}, {:.3}, {:.3} mm",
                                bounds[0], bounds[1], bounds[2],
                            ));
                            if self.kind.is_solid() && self.material_density_g_cm3 > 0.0 {
                                let weight_g =
                                    analysis.volume_mm3 * self.material_density_g_cm3 / 1000.0;
                                ui.label(format!("Estimated metal weight  {weight_g:.3} g"));
                            } else if self.kind.is_solid() {
                                ui.label("Set density for weight estimate.");
                            }
                        } else {
                            ui.label("Regenerate for measurements.");
                        }
                    });
                ui.add_space(12.0);
                ui.separator();
                ui.label(egui::RichText::new("Document").strong());
                ui.label(egui::RichText::new(file_name(Path::new(&self.project_path))).small());
                if ui.button("Save project").clicked() {
                    requested_save_project = true;
                }
                if ui.button("Save project as…").clicked() {
                    requested_save_project_as = true;
                }
                    });
                self.layer_name_drafts = layer_name_drafts;
                self.object_name_drafts = object_name_drafts;
                if create_layer_requested {
                    self.create_scene_layer();
                }
                if let Some((id, name)) = requested_layer_rename {
                    self.rename_scene_layer(id, name);
                }
                if let Some(id) = requested_layer_delete {
                    self.delete_empty_scene_layer(id);
                }
                for id in requested_layer_visibility {
                    self.toggle_scene_layer_visibility(id);
                }
                for id in requested_layer_locks {
                    self.toggle_scene_layer_lock(id);
                }
                if requested_active_layer != self.active_layer_id {
                    self.active_layer_id = requested_active_layer;
                    self.set_status(
                        self.scene_layers.iter().find(|layer| layer.id == self.active_layer_id)
                            .map(|layer| format!("Active layer · {}", layer.name))
                            .unwrap_or_else(|| "Active layer changed".into()),
                        false,
                    );
                }
                if assign_selection_requested {
                    self.assign_selection_to_active_layer();
                }
                if let Some(layer_id) = requested_layer_selection {
                    self.select_objects_on_layer(layer_id);
                }
                if requested_select_by_type {
                    self.select_objects_by_type();
                }
                if requested_select_similar {
                    self.select_similar_objects();
                }
                if requested_group_selection {
                    self.group_selected_scene_objects();
                }
                if requested_ungroup_selection {
                    self.ungroup_selected_scene_objects();
                }
                if requested_delete_selection {
                    self.delete_selected_scene_objects();
                }
                if requested_hide_selection {
                    self.hide_selected_scene_objects();
                }
                if requested_show_hidden {
                    self.show_all_hidden_scene_objects();
                }
                for (id, visible) in requested_object_visibility {
                    self.set_scene_object_visibility(id, visible);
                }
                for (id, locked) in requested_object_locks {
                    self.set_scene_object_locked(id, locked);
                }
                if let Some((id, name)) = requested_object_rename {
                    self.rename_scene_object(id, name);
                }
                if let Some(id) = requested_delete {
                    self.delete_scene_object(id);
                } else if let Some((id, additive)) = requested_selection {
                    if additive {
                        self.toggle_scene_selection(id);
                    } else {
                        self.load_scene_item_into_editor(id);
                    }
                }
                if requested_save_project_as {
                    self.save_project_as();
                } else if requested_save_project {
                    self.save_project();
                }
            });
    }

    fn select_tool_kind(&mut self, kind: PrimitiveKind) {
        self.copy_session = None;
        self.curve_draft = None;
        self.curve_drawing_mode = CurveDrawingMode::Points;
        let previous_kind = self.kind;
        if previous_kind == kind {
            if self.selected_object_id.is_some() {
                self.transform.translation_mm = [0.0; 3];
            }
            self.interaction_mode = InteractionMode::Place;
            self.clear_scene_selection();
            self.dragging_gumball_handle = None;
            self.gumball_transform_drag = None;
            return;
        }
        let circle_radius = self.parameters_mm[0];
        let ellipse_radii = [self.parameters_mm[0], self.parameters_mm[1]];
        let arc_radius = self.parameters_mm[0];
        let previous_revolution_angle_deg = self.revolution_angle_deg;
        let uses_surface_revolution = |kind| {
            matches!(
                kind,
                PrimitiveKind::RevolvedSurface | PrimitiveKind::RevolvedBezierSurface
            )
        };
        self.kind = kind;
        self.parameters_mm = kind.defaults();
        self.transform = TransformParams::IDENTITY;
        self.clear_scene_selection();
        self.interaction_mode = InteractionMode::Place;
        self.dragging_gumball_handle = None;
        self.gumball_transform_drag = None;
        self.revolution_angle_deg =
            if uses_surface_revolution(previous_kind) && uses_surface_revolution(kind) {
                previous_revolution_angle_deg
            } else {
                360.0
            };
        if kind.uses_arc() && !previous_kind.uses_arc() {
            self.arc = ArcFeature::default();
        }
        if kind.uses_line() && !previous_kind.uses_line() {
            self.line = LineFeature::default();
        }
        let is_bezier = |kind| {
            matches!(
                kind,
                PrimitiveKind::BezierCurve
                    | PrimitiveKind::BezierSurface
                    | PrimitiveKind::RevolvedBezierSurface
            )
        };
        let entering_bezier = is_bezier(kind) && !is_bezier(previous_kind);
        let leaving_bezier = is_bezier(previous_kind) && !is_bezier(kind);
        if (kind.uses_open_polyline() && !previous_kind.uses_open_polyline())
            || entering_bezier
            || leaving_bezier
        {
            self.open_polyline = if kind == PrimitiveKind::RevolvedBezierSurface && entering_bezier
            {
                OpenPolylineFeature::revolved_bezier_default()
            } else if entering_bezier {
                OpenPolylineFeature::bezier_default()
            } else if kind == PrimitiveKind::RevolvedSurface {
                OpenPolylineFeature::revolved_surface_default()
            } else {
                OpenPolylineFeature::default()
            };
        }
        if previous_kind.is_circle_stage() && kind.is_circle_stage() {
            self.parameters_mm[0] = circle_radius;
        }
        if previous_kind.is_ellipse_stage() && kind.is_ellipse_stage() {
            self.parameters_mm[0] = ellipse_radii[0];
            self.parameters_mm[1] = ellipse_radii[1];
        }
        if previous_kind.uses_arc() && kind.uses_arc() {
            self.parameters_mm[0] = arc_radius;
        }
        if !(previous_kind.uses_profile() && kind.uses_profile()) {
            self.profile = if kind == PrimitiveKind::RevolvedSolid {
                super::default_revolved_profile()
            } else {
                PolygonProfile::default()
            };
        }
        if !kind.is_solid() {
            self.boolean_enabled = false;
            self.array_enabled = false;
        }
        self.analysis = None;
        self.preview_mesh = None;
        self.set_status(
            "Tool changed. Profile points carry from curve to surface to solid.",
            false,
        );
    }

    fn select_rectangle_tool(&mut self) {
        self.select_tool_kind(PrimitiveKind::PolylineCurve);
        self.curve_drawing_mode = CurveDrawingMode::Rectangle;
        self.interaction_mode = InteractionMode::Place;
        self.set_status("Rectangle tool · click two opposite corners.", false);
    }

    fn show_new_project_confirmation(&mut self, context: &egui::Context) {
        if !self.new_project_confirm_open {
            return;
        }

        let mut open = self.new_project_confirm_open;
        let mut action = None;
        let mut cancelled = false;
        egui::Window::new("Start a new project?")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(context, |ui| {
                ui.label(format!(
                    "This scene contains {} object(s). Save it before clearing the canvas?",
                    self.scene_objects.len()
                ));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Save and start new").clicked() {
                        action = Some(true);
                    }
                    if ui.button("Discard and start new").clicked() {
                        action = Some(false);
                    }
                    if ui.button("Cancel").clicked() {
                        cancelled = true;
                    }
                });
            });
        if cancelled {
            open = false;
        }
        self.new_project_confirm_open = open;

        if let Some(save_first) = action {
            if !save_first || self.save_project() {
                self.new_project_confirm_open = false;
                self.new_project();
            }
        }
    }

    fn show_command_palette(&mut self, context: &egui::Context) {
        if !self.command_palette_open {
            return;
        }
        let mut selected_kind = None;
        let mut selected_rectangle = false;
        let mut open = self.command_palette_open;
        egui::Window::new("Find a modeling tool")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(410.0)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(context, |ui| {
                ui.label("Search curves, surfaces, solids, and jewelry tools");
                let search = ui.add(
                    egui::TextEdit::singleline(&mut self.tool_search)
                        .hint_text("Try “circle”, “revolve”, or “ring”")
                        .desired_width(f32::INFINITY),
                );
                if self.palette_focus_pending {
                    search.request_focus();
                    self.palette_focus_pending = false;
                }
                ui.add_space(6.0);
                egui::ScrollArea::vertical()
                    .max_height(360.0)
                    .show(ui, |ui| {
                        let query = self.tool_search.to_lowercase();
                        let mut section = "";
                        for (group, kind) in available_tools() {
                            let label = kind.display_name();
                            let label_matches = query.is_empty()
                                || label.to_lowercase().contains(&query)
                                || group.to_lowercase().contains(&query);
                            let rectangle_matches = *kind == PrimitiveKind::PolylineCurve
                                && (query.is_empty()
                                    || "rectangle".contains(&query)
                                    || group.to_lowercase().contains(&query));
                            if !label_matches && !rectangle_matches {
                                continue;
                            }
                            if section != *group {
                                section = *group;
                                ui.add_space(4.0);
                                ui.label(egui::RichText::new(*group).small().color(ACCENT));
                            }
                            if label_matches {
                                if ui
                                    .selectable_label(
                                        self.kind == *kind
                                            && (kind != &PrimitiveKind::PolylineCurve
                                                || self.curve_drawing_mode
                                                    == CurveDrawingMode::Points),
                                        format!("  {label}"),
                                    )
                                    .clicked()
                                {
                                    selected_kind = Some(*kind);
                                }
                            }
                            if rectangle_matches
                                && ui
                                    .selectable_label(
                                        self.kind == PrimitiveKind::PolylineCurve
                                            && self.curve_drawing_mode
                                                == CurveDrawingMode::Rectangle,
                                        "  Rectangle",
                                    )
                                    .clicked()
                            {
                                selected_rectangle = true;
                            }
                        }
                        if !available_tools().iter().any(|(group, kind)| {
                            let label = kind.display_name().to_lowercase();
                            query.is_empty()
                                || label.contains(&query)
                                || group.to_lowercase().contains(&query)
                        }) && !(query.is_empty() || "rectangle".contains(&query))
                        {
                            ui.label("No matching tools");
                        }
                    });
                if ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                    let query = self.tool_search.to_lowercase();
                    if !query.is_empty() && "rectangle".contains(&query) {
                        selected_rectangle = true;
                    } else {
                        selected_kind = available_tools()
                            .iter()
                            .find(|(group, kind)| {
                                let label = kind.display_name().to_lowercase();
                                query.is_empty()
                                    || label.contains(&query)
                                    || group.to_lowercase().contains(&query)
                            })
                            .map(|(_, kind)| *kind);
                    }
                }
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new("Enter selects first match · Esc closes · Ctrl+K opens")
                        .small()
                        .color(Color32::GRAY),
                );
            });
        self.command_palette_open = open;
        if selected_rectangle {
            self.select_rectangle_tool();
            self.command_palette_open = false;
        } else if let Some(kind) = selected_kind {
            self.select_tool_kind(kind);
            self.command_palette_open = false;
        }
        if context.input(|input| input.key_pressed(egui::Key::Escape)) {
            self.command_palette_open = false;
        }
    }

    fn show_preview(&mut self, ui: &mut egui::Ui) {
        let (toggle_endpoint_snap, toggle_midpoint_snap, toggle_center_snap, toggle_grid_snap) = ui.input(|input| {
            (
                input.key_pressed(egui::Key::F3),
                input.key_pressed(egui::Key::F4),
                input.key_pressed(egui::Key::F5),
                input.key_pressed(egui::Key::F9),
            )
        });
        if toggle_endpoint_snap {
            self.object_snaps.endpoint = !self.object_snaps.endpoint;
        }
        if toggle_midpoint_snap {
            self.object_snaps.midpoint = !self.object_snaps.midpoint;
        }
        if toggle_center_snap {
            self.object_snaps.center = !self.object_snaps.center;
        }
        if toggle_grid_snap {
            self.grid_snap_enabled = !self.grid_snap_enabled;
        }
        ui.horizontal(|ui| {
            ui.heading("Viewport");
            ui.label(
                egui::RichText::new(match self.interaction_mode {
                    InteractionMode::Select => match self.gumball_mode {
                        GumballMode::Move => "Select · drag object or move handles",
                        GumballMode::Rotate => "Select · drag a colored ring to rotate",
                        GumballMode::Scale => "Select · drag a colored handle to scale",
                    },
                    InteractionMode::Place => {
                        match self.curve_draft.as_ref().map(|draft| draft.kind) {
                            Some(PrimitiveKind::LineCurve) => "Line · click the start and endpoint",
                            Some(PrimitiveKind::OpenPolylineCurve) => {
                                "Open polyline · click vertices, then finish"
                            }
                            Some(PrimitiveKind::PolylineCurve)
                                if self.curve_draft.as_ref().is_some_and(|draft| {
                                    draft.drawing_mode == CurveDrawingMode::Rectangle
                                }) =>
                            {
                                "Rectangle · click opposite corners"
                            }
                            Some(PrimitiveKind::PolylineCurve) => {
                                "Closed polyline · click profile points, then finish"
                            }
                            Some(PrimitiveKind::CircleCurve) => {
                                "Circle · click center, then circumference"
                            }
                            Some(PrimitiveKind::EllipseCurve) => {
                                "Ellipse · click center, major end, and minor-axis distance"
                            }
                            Some(PrimitiveKind::ArcCurve) => {
                                "Arc · click center, start, then counter-clockwise end"
                            }
                            None if self.kind == PrimitiveKind::CircleCurve => {
                                "Circle · click center, then circumference"
                            }
                            None if self.kind == PrimitiveKind::EllipseCurve => {
                                "Ellipse · click center, major end, and minor-axis distance"
                            }
                            None if self.kind == PrimitiveKind::ArcCurve => {
                                "Arc · click center, start, then counter-clockwise end"
                            }
                            None if self.curve_drawing_mode == CurveDrawingMode::Rectangle => {
                                "Rectangle · click two opposite corners"
                            }
                            _ => "Place · click canvas to add another",
                        }
                    }
                    InteractionMode::Copy => match self
                        .copy_session
                        .as_ref()
                        .and_then(|session| session.base_point_mm)
                    {
                        Some(_) => "Copy · click target points to repeat · Esc to finish",
                        None => "Copy · click a base point",
                    },
                })
                .small()
                .color(Color32::GRAY),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .selectable_label(self.viewport_layout == ViewportLayout::Four, "4 views")
                    .clicked()
                {
                    self.viewport_layout = ViewportLayout::Four;
                }
                if ui
                    .selectable_label(self.viewport_layout == ViewportLayout::Single, "Single")
                    .clicked()
                {
                    self.viewport_layout = ViewportLayout::Single;
                }
                if ui
                    .selectable_label(self.interaction_mode == InteractionMode::Place, "Place")
                    .clicked()
                {
                    self.copy_session = None;
                    self.curve_draft = None;
                    if self.selected_object_id.is_some() {
                        self.transform.translation_mm = [0.0; 3];
                    }
                    self.interaction_mode = InteractionMode::Place;
                    self.clear_scene_selection();
                    self.analysis = None;
                    self.preview_mesh = None;
                }
                if ui
                    .selectable_label(self.interaction_mode == InteractionMode::Copy, "Copy")
                    .on_hover_text(
                        "Select objects, then set a base point and click one or more target points",
                    )
                    .clicked()
                {
                    self.begin_interactive_copy();
                }
                if ui
                    .selectable_label(self.interaction_mode == InteractionMode::Select, "Select")
                    .clicked()
                {
                    self.copy_session = None;
                    self.curve_draft = None;
                    self.interaction_mode = InteractionMode::Select;
                    self.clear_scene_selection();
                    self.analysis = None;
                    self.preview_mesh = None;
                }
                if ui.selectable_label(self.wireframe, "Edges").clicked() {
                    self.wireframe = true;
                }
                if ui.selectable_label(!self.wireframe, "Shaded").clicked() {
                    self.wireframe = false;
                }
                for (preset, label, yaw, elevation) in [
                    (ViewPreset::Right, "Right", std::f32::consts::FRAC_PI_2, 0.0),
                    (ViewPreset::Front, "Front", 0.0, 0.0),
                    (ViewPreset::Top, "Top", 0.0, 1.55),
                    (ViewPreset::Isometric, "Iso", 0.65, 0.42),
                ] {
                    if ui
                        .selectable_label(self.viewports[self.active_view].preset == preset, label)
                        .clicked()
                    {
                        self.set_view(preset, yaw, elevation);
                    }
                }
                if ui
                    .button("Fit")
                    .on_hover_text("Fit the whole model in the viewport")
                    .clicked()
                {
                    self.fit_viewports();
                }
            });
        });
        if let Some((point_count, can_finish)) = self
            .curve_draft
            .as_ref()
            .map(|draft| (draft.points_mm.len(), draft.can_finish()))
        {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(format!("Curve draft · {point_count} point(s)"))
                        .small()
                        .color(ACCENT),
                );
                if ui.small_button("Undo point  Ctrl+Z").clicked() {
                    self.undo_curve_draft_point();
                }
                if ui
                    .add_enabled(can_finish, egui::Button::new("Finish curve"))
                    .clicked()
                {
                    self.finish_curve_draft();
                }
                if ui.small_button("Cancel draft  Esc").clicked() {
                    self.curve_draft = None;
                    self.set_status("Curve draft cancelled.", false);
                }
            });
        }
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Snaps").small().color(Color32::GRAY));
            if ui
                .selectable_label(self.grid_snap_enabled, "Grid")
                .on_hover_text("Snap placements and viewport moves to the construction grid (F9)")
                .clicked()
            {
                self.grid_snap_enabled = !self.grid_snap_enabled;
            }
            if ui.selectable_label(self.object_snaps.endpoint, "End")
                .on_hover_text("Snap placements and moves to curve endpoints and polyline vertices (F3)")
                .clicked()
            {
                self.object_snaps.endpoint = !self.object_snaps.endpoint;
            }
            if ui.selectable_label(self.object_snaps.midpoint, "Mid")
                .on_hover_text("Snap placements and moves to line, polyline, arc, and Bezier midpoints (F4)")
                .clicked()
            {
                self.object_snaps.midpoint = !self.object_snaps.midpoint;
            }
            if ui.selectable_label(self.object_snaps.center, "Cen")
                .on_hover_text("Snap placements and moves to circle, ellipse, and arc centers (F5)")
                .clicked()
            {
                self.object_snaps.center = !self.object_snaps.center;
            }
            if self.grid_snap_enabled {
                ui.add(
                    egui::DragValue::new(&mut self.grid_snap_spacing_mm)
                        .speed(0.1)
                        .range(0.01..=1000.0)
                        .suffix(" mm"),
                );
            }
        });
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Gumball").small().color(Color32::GRAY));
            for (mode, label) in [
                (GumballMode::Move, "Move"),
                (GumballMode::Rotate, "Rotate"),
                (GumballMode::Scale, "Scale"),
            ] {
                if ui
                    .selectable_label(self.gumball_mode == mode, label)
                    .clicked()
                {
                    self.gumball_mode = mode;
                    self.dragging_gumball_handle = None;
                    self.gumball_transform_drag = None;
                }
            }
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Tessellation").small().color(Color32::GRAY));
            ui.add(
                egui::DragValue::new(&mut self.tessellation_linear_deflection_mm)
                    .speed(0.01)
                    .range(0.001..=1.0)
                    .suffix(" mm linear"),
            );
            ui.add(
                egui::DragValue::new(&mut self.tessellation_angular_deflection_rad)
                    .speed(0.01)
                    .range(0.01..=1.5)
                    .suffix(" rad angular"),
            );
        });
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Navigation").small().color(Color32::GRAY));
            ui.add(
                egui::DragValue::new(&mut self.navigation_smooth_speed)
                    .speed(0.5)
                    .range(1.0..=60.0)
                    .suffix(" speed"),
            );
        });
        ui.add_space(6.0);
        if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
            if self.interaction_mode == InteractionMode::Copy {
                self.finish_interactive_copy();
            } else if self.curve_draft.is_some() {
                self.curve_draft = None;
                self.interaction_mode = InteractionMode::Select;
                self.clear_scene_selection();
                self.set_status("Command cancelled.", false);
            } else {
                self.cancel_gumball_transform();
                self.selection_drag = None;
                self.interaction_mode = InteractionMode::Select;
                self.clear_scene_selection();
                self.set_status("Ready.", false);
            }
        }
        self.show_viewport_layout(ui);
    }

    fn show_viewport_layout(&mut self, ui: &mut egui::Ui) {
        match self.viewport_layout {
            ViewportLayout::Single => self.show_viewport_canvas(ui, self.active_view),
            ViewportLayout::Four => {
                let size = ui.available_size();
                let gap = 6.0;
                let cell_size = Vec2::new(
                    ((size.x - gap) * 0.5).max(80.0),
                    ((size.y - gap) * 0.5).max(80.0),
                );
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        self.show_viewport_panel(ui, 0, cell_size);
                        ui.add_space(gap);
                        self.show_viewport_panel(ui, 1, cell_size);
                    });
                    ui.add_space(gap);
                    ui.horizontal(|ui| {
                        self.show_viewport_panel(ui, 2, cell_size);
                        ui.add_space(gap);
                        self.show_viewport_panel(ui, 3, cell_size);
                    });
                });
            }
        }
    }

    fn show_viewport_panel(&mut self, ui: &mut egui::Ui, index: usize, size: Vec2) {
        ui.allocate_ui_with_layout(size, egui::Layout::top_down(egui::Align::Min), |ui| {
            egui::Frame::new()
                .fill(CARD)
                .stroke(Stroke::new(
                    if self.active_view == index { 1.5 } else { 1.0 },
                    if self.active_view == index {
                        ACCENT
                    } else {
                        EDGE
                    },
                ))
                .inner_margin(8)
                .show(ui, |ui| {
                    ui.set_min_size((size - Vec2::splat(16.0)).max(Vec2::splat(40.0)));
                    ui.horizontal(|ui| {
                        let title = view_name(self.viewports[index].preset);
                        ui.label(egui::RichText::new(title).strong());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                egui::RichText::new(if self.active_view == index {
                                    "Active"
                                } else {
                                    ""
                                })
                                .small()
                                .color(ACCENT),
                            );
                        });
                    });
                    ui.add_space(4.0);
                    self.show_viewport_canvas(ui, index);
                });
        });
    }

    fn show_viewport_canvas(&mut self, ui: &mut egui::Ui, index: usize) {
        let size = ui.available_size();
        let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
        let camera_state = self.viewports[index];
        let camera = scene_camera(rect, &self.scene_objects, camera_state);
        let additive_selection = ui.input(|input| input.modifiers.command || input.modifiers.shift);

        if response.drag_started_by(egui::PointerButton::Primary)
            && self.interaction_mode == InteractionMode::Select
        {
            self.active_view = index;
            self.selection_drag = None;
            let press_position = ui
                .input(|input| input.pointer.press_origin())
                .or_else(|| response.interact_pointer_pos());
            if let Some(pointer) = press_position {
                let gumball_handle =
                    scene_selection_origin(&self.scene_objects, &self.selected_object_ids)
                        .and_then(|origin| {
                            gumball_handle_at(camera, origin, self.gumball_mode, pointer)
                        });
                if let Some(handle) = gumball_handle {
                    self.dragging_gumball_handle = Some(handle);
                    self.dragging_object_id = None;
                    match handle {
                        GumballHandle::MoveAxis(axis) => {
                            self.gumball_transform_drag = None;
                            self.set_status(
                                format!(
                                    "Move gumball · dragging {} axis",
                                    gumball_axis_label(axis)
                                ),
                                false,
                            );
                        }
                        GumballHandle::MovePlane(axis_a, axis_b) => {
                            self.gumball_transform_drag = None;
                            self.set_status(
                                format!(
                                    "Move gumball · dragging {} plane",
                                    gumball_plane_label(axis_a, axis_b)
                                ),
                                false,
                            );
                        }
                        GumballHandle::RotateAxis(axis) | GumballHandle::ScaleAxis(axis) => {
                            self.pending_drag_start = None;
                            self.gumball_transform_drag = Some(GumballTransformDrag {
                                handle,
                                last_pointer: pointer,
                                pivot_world_mm: scene_selection_origin(
                                    &self.scene_objects,
                                    &self
                                        .scene_objects
                                        .iter()
                                        .filter(|item| {
                                            self.selected_object_ids.contains(&item.data.id)
                                                && item.is_selectable()
                                        })
                                        .map(|item| item.data.id)
                                        .collect(),
                                )
                                .unwrap_or([0.0; 3])
                                .map(f64::from),
                                before: self
                                    .scene_objects
                                    .iter()
                                    .filter(|item| {
                                        self.selected_object_ids.contains(&item.data.id)
                                            && item.is_selectable()
                                    })
                                    .map(|item| item.data)
                                    .collect(),
                            });
                            let action = if matches!(handle, GumballHandle::RotateAxis(_)) {
                                "rotating"
                            } else {
                                "scaling"
                            };
                            self.set_status(
                                format!(
                                    "Gumball · {action} around {} axis",
                                    gumball_axis_label(axis)
                                ),
                                false,
                            );
                        }
                    }
                } else if let Some(id) = pick_scene_object(&self.scene_objects, pointer, camera) {
                    if additive_selection {
                        self.selected_object_ids.insert(id);
                        self.load_scene_item_properties(id);
                    } else {
                        self.load_scene_item_into_editor(id);
                    }
                    self.dragging_gumball_handle = None;
                    self.gumball_transform_drag = None;
                    self.dragging_object_id = Some(id);
                } else {
                    self.dragging_gumball_handle = None;
                    self.gumball_transform_drag = None;
                    self.dragging_object_id = None;
                    self.selection_drag = Some(SelectionDrag {
                        view_index: index,
                        start: pointer,
                        additive: additive_selection,
                    });
                }
                if self.dragging_object_id.is_some()
                    || matches!(
                        self.dragging_gumball_handle,
                        Some(GumballHandle::MoveAxis(_) | GumballHandle::MovePlane(_, _))
                    )
                {
                    self.start_scene_drag();
                }
            }
        }
        if response.dragged() {
            let motion = response.drag_motion();
            if response.dragged_by(egui::PointerButton::Middle) {
                let state = &mut self.viewports[index];
                let rect_width = rect.width();
                let rect_height = rect.height();
                state.pan_target(motion);
                state.target_pan.x = state.target_pan.x.clamp(-rect_width * 0.4, rect_width * 0.4);
                state.target_pan.y = state.target_pan.y.clamp(-rect_height * 0.4, rect_height * 0.4);
            } else if response.dragged_by(egui::PointerButton::Primary)
                && self.interaction_mode == InteractionMode::Select
                && self.dragging_gumball_handle.is_some()
            {
                match self.dragging_gumball_handle {
                    Some(GumballHandle::MoveAxis(axis)) => {
                        if let Some(amount) = camera.gumball_axis_delta(axis, motion) {
                            let mut delta = [0.0; 3];
                            let mut constrained_axes = [false; 3];
                            delta[axis] = amount;
                            constrained_axes[axis] = true;
                            self.move_selected_scene_objects_snapped(
                                delta,
                                camera,
                                Some(constrained_axes),
                            );
                        }
                    }
                    Some(GumballHandle::MovePlane(axis_a, axis_b)) => {
                        if let Some(delta) = camera.gumball_plane_delta(axis_a, axis_b, motion) {
                            let mut constrained_axes = [false; 3];
                            constrained_axes[axis_a] = true;
                            constrained_axes[axis_b] = true;
                            self.move_selected_scene_objects_snapped(
                                delta,
                                camera,
                                Some(constrained_axes),
                            );
                        }
                    }
                    Some(GumballHandle::RotateAxis(_) | GumballHandle::ScaleAxis(_)) => {
                        if let Some(pointer) = response.interact_pointer_pos() {
                            self.update_gumball_transform(camera, pointer);
                        }
                    }
                    None => {}
                }
            } else if response.dragged_by(egui::PointerButton::Primary)
                && self.interaction_mode == InteractionMode::Select
                && self.dragging_object_id.is_some()
            {
                if let Some(delta) = camera.drag_delta(motion) {
                    self.move_selected_scene_objects_snapped(
                        delta,
                        camera,
                        camera.drag_constraint_axes(),
                    );
                }
            } else if response.dragged_by(egui::PointerButton::Primary)
                && self.interaction_mode == InteractionMode::Select
                && self
                    .selection_drag
                    .is_some_and(|drag| drag.view_index == index)
            {
                // Apply the selection only when the drag ends.
            } else if response.dragged_by(egui::PointerButton::Secondary) {
                let state = &mut self.viewports[index];
                let is_ortho = matches!(state.preset, ViewPreset::Top | ViewPreset::Front | ViewPreset::Right);
                let modifiers = ui.input(|i| i.modifiers);
                if modifiers.ctrl {
                    // Ctrl+Right = zoom (Rhino behavior)
                    state.zoom_target((motion.y * -0.01).exp());
                } else if modifiers.shift || is_ortho {
                    // Shift+Right = pan in all views; Right-click in ortho = pan (Rhino behavior)
                    state.pan_target(motion);
                } else {
                    // Right-click in perspective = orbit (Rhino behavior)
                    state.orbit_target(motion.x * 0.012, motion.y * 0.010);
                }
                self.active_view = index;
            }
        }
        if response.drag_stopped_by(egui::PointerButton::Primary) {
            if let Some(drag) = self.selection_drag.filter(|drag| drag.view_index == index) {
                let end = ui
                    .input(|input| input.pointer.interact_pos())
                    .or_else(|| response.interact_pointer_pos())
                    .unwrap_or(drag.start);
                self.finish_window_selection(drag, end, camera);
                self.selection_drag = None;
            }
            if matches!(
                self.dragging_gumball_handle,
                Some(GumballHandle::MoveAxis(_) | GumballHandle::MovePlane(_, _))
            ) || self.dragging_object_id.is_some()
            {
                self.finish_scene_drag();
            }
            self.finish_gumball_transform();
            self.dragging_object_id = None;
            self.dragging_gumball_handle = None;
        }
        if response.hovered()
            && !ui.ctx().egui_wants_keyboard_input()
            && ui.input(|input| input.key_pressed(egui::Key::Enter))
            && self
                .curve_draft
                .as_ref()
                .is_some_and(|draft| draft.view_index == index && draft.can_finish())
        {
            self.finish_curve_draft();
        }
        if response.clicked() {
            self.active_view = index;
            if let Some(pointer) = response.interact_pointer_pos() {
                match self.interaction_mode {
                    InteractionMode::Place => {
                        if let Some(snapped) = snapped_placement_point(
                            pointer,
                            camera,
                            &self.scene_objects,
                            self.grid_snap_enabled,
                            self.object_snaps,
                            self.grid_snap_spacing_mm,
                        ) {
                            self.handle_tool_viewport_click(snapped.position_mm, camera, index);
                        } else {
                            self.set_status(
                                "Could not map this click onto the active construction plane.",
                                true,
                            );
                        }
                    }
                    InteractionMode::Copy => {
                        if let Some(snapped) = snapped_placement_point(
                            pointer,
                            camera,
                            &self.scene_objects,
                            self.grid_snap_enabled,
                            self.object_snaps,
                            self.grid_snap_spacing_mm,
                        ) {
                            self.handle_copy_viewport_click(snapped.position_mm);
                        } else {
                            self.set_status(
                                "Could not map this click onto the active construction plane.",
                                true,
                            );
                        }
                    }
                    InteractionMode::Select => {
                        if let Some(id) = pick_scene_object(&self.scene_objects, pointer, camera) {
                            if additive_selection {
                                self.toggle_scene_selection(id);
                            } else {
                                self.load_scene_item_into_editor(id);
                            }
                        } else {
                            if !additive_selection {
                                self.clear_scene_selection();
                                self.analysis = None;
                                self.preview_mesh = None;
                            }
                        }
                    }
                }
                if response.double_clicked()
                    && self.curve_draft.as_ref().is_some_and(|draft| {
                        draft.kind != PrimitiveKind::LineCurve && draft.can_finish()
                    })
                {
                    self.finish_curve_draft();
                }
            }
        }
        if response.hovered() {
            let scroll = ui.input(|input| input.smooth_scroll_delta.y);
            if scroll.abs() > f32::EPSILON {
                self.viewports[index].zoom_target((scroll * 0.0015).exp());
            }
        }
        let hover_position = if response.hovered()
            && self
                .curve_draft
                .as_ref()
                .is_none_or(|draft| draft.view_index == index)
            && matches!(
                self.interaction_mode,
                InteractionMode::Place | InteractionMode::Copy
            ) {
            response.interact_pointer_pos().and_then(|pointer| {
                snapped_placement_point(
                    pointer,
                    camera,
                    &self.scene_objects,
                    self.grid_snap_enabled,
                    self.object_snaps,
                    self.grid_snap_spacing_mm,
                )
            })
        } else {
            None
        };
        let mut copy_preview = self.copy_viewport_preview(hover_position);
        if self.interaction_mode == InteractionMode::Place
            && self.curve_draft.is_none()
            && !matches!(
                self.kind,
                PrimitiveKind::LineCurve
                    | PrimitiveKind::OpenPolylineCurve
                    | PrimitiveKind::PolylineCurve
                    | PrimitiveKind::CircleCurve
                    | PrimitiveKind::EllipseCurve
                    | PrimitiveKind::ArcCurve
            )
        {
            if let Some(position_mm) = hover_position.map(|point| point.position_mm) {
                if let Ok(model) = self.current_model() {
                    if let Ok(preview) = placement_preview_item(model, position_mm) {
                        copy_preview.objects.push(preview);
                    }
                }
            }
        }
        let painter = ui.painter().with_clip_rect(rect);
        draw_scene_preview(
            &painter,
            rect,
            &self.scene_objects,
            camera,
            &self.selected_object_ids,
            self.interaction_mode,
            self.kind,
            self.curve_drawing_mode,
            hover_position,
            self.wireframe,
            self.grid_snap_enabled.then_some(self.grid_snap_spacing_mm),
            &copy_preview,
            self.curve_draft.as_ref(),
        );
        if self.interaction_mode == InteractionMode::Select {
            if let Some(origin) =
                scene_selection_origin(&self.scene_objects, &self.selected_object_ids)
            {
                draw_gumball(&painter, camera, origin, self.gumball_mode);
            }
        }
        if let Some(drag) = self.selection_drag.filter(|drag| drag.view_index == index) {
            if let Some(end) = ui
                .input(|input| input.pointer.interact_pos())
                .or_else(|| response.interact_pointer_pos())
            {
                draw_selection_marquee(&painter, drag.start, end);
            }
        }
    }

    fn finish_window_selection(&mut self, drag: SelectionDrag, end: Pos2, camera: SceneCamera) {
        let selection_rect = egui::Rect::from_two_pos(drag.start, end);
        if selection_rect.width() < 2.0 || selection_rect.height() < 2.0 {
            return;
        }
        let window_select = end.x >= drag.start.x;
        let selected_ids: BTreeSet<_> = select_scene_objects_in_rect(
            &self.scene_objects,
            camera,
            selection_rect,
            window_select,
        )
        .into_iter()
        .collect();
        let selected = expand_scene_selection_to_groups(&self.scene_objects, &selected_ids);
        if !drag.additive {
            self.clear_scene_selection();
        }
        self.selected_object_ids.extend(selected);
        if let Some(id) = self
            .selected_object_id
            .filter(|id| self.selected_object_ids.contains(id))
            .or_else(|| {
                self.scene_objects
                    .iter()
                    .find(|item| self.selected_object_ids.contains(&item.data.id))
                    .map(|item| item.data.id)
            })
        {
            self.load_scene_item_properties(id);
        } else {
            self.selected_object_id = None;
            self.reset_editor_tool();
        }
        let mode = if window_select { "Window" } else { "Crossing" };
        self.set_status(
            format!(
                "{mode} selection · {} object(s) selected",
                self.selected_object_ids.len()
            ),
            false,
        );
    }

    fn show_status_bar(&self, ui: &mut egui::Ui) {
        let color = if self.status_is_error {
            MATRIX_ERROR
        } else {
            MATRIX_GREEN
        };
        egui::Frame::new()
            .fill(SURFACE)
            .inner_margin(egui::Margin::symmetric(12, 6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("●").color(color));
                    ui.label(egui::RichText::new(&self.status).color(color));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            egui::RichText::new("Millimetres")
                                .small()
                                .color(Color32::GRAY),
                        );
                    });
                });
            });
    }

    fn show_command_line(&mut self, ui: &mut egui::Ui) {
        let mut submitted = false;
        egui::Frame::new()
            .fill(CARD)
            .stroke(Stroke::new(1.0, EDGE))
            .inner_margin(egui::Margin::symmetric(10, 5))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Command:").strong().color(ACCENT));
                    let response = ui.add(
                        egui::TextEdit::singleline(&mut self.command_line)
                            .hint_text("Box · Line · Rectangle · Move · Delete · Undo")
                            .desired_width(f32::INFINITY),
                    );
                    submitted = response.lost_focus()
                        && ui.input(|input| input.key_pressed(egui::Key::Enter));
                    if submitted {
                        response.request_focus();
                    }
                });
            });
        if submitted {
            let command = std::mem::take(&mut self.command_line);
            self.run_editor_command(&command);
        }
    }

    fn run_editor_command(&mut self, input: &str) {
        let command = input.trim();
        if command.is_empty() {
            return;
        }
        let mut words = command.split_whitespace();
        let verb = words.next().unwrap_or_default().to_ascii_lowercase();
        let arguments: Vec<_> = words.collect();
        match verb.as_str() {
            "rectangle" if arguments.is_empty() => {
                self.select_rectangle_tool();
                return;
            }
            "arc" if arguments.is_empty() => {
                self.select_tool_kind(PrimitiveKind::ArcCurve);
                self.set_status(
                    "Arc tool · click center, start, then counter-clockwise end.",
                    false,
                );
                return;
            }
            "undo" if arguments.is_empty() => {
                if !self.undo_curve_draft_point() {
                    self.undo_scene_edit();
                }
                return;
            }
            "delete" | "erase" if arguments.is_empty() => {
                self.delete_selected_scene_objects();
                return;
            }
            "finish" if arguments.is_empty() => {
                self.finish_curve_draft();
                return;
            }
            "cancel" if arguments.is_empty() => {
                if self.curve_draft.take().is_some() {
                    self.set_status("Curve draft cancelled.", false);
                } else if self.interaction_mode == InteractionMode::Copy {
                    self.finish_interactive_copy();
                }
                return;
            }
            "redo" if arguments.is_empty() => {
                self.redo_scene_edit();
                return;
            }
            "select" if arguments.is_empty() => {
                self.copy_session = None;
                self.curve_draft = None;
                self.interaction_mode = InteractionMode::Select;
                self.cancel_gumball_transform();
                self.set_status(
                    "Select mode · click an object or type Select <object id>.",
                    false,
                );
                return;
            }
            "select" if arguments.len() == 1 => {
                match arguments[0].parse::<u64>() {
                    Ok(id)
                        if self
                            .scene_objects
                            .iter()
                            .any(|item| item.data.id == id && item.is_selectable()) =>
                    {
                        self.load_scene_item_into_editor(id);
                    }
                    Ok(id) if self.scene_objects.iter().any(|item| item.data.id == id) => {
                        self.set_status(format!("Object {id} is hidden or locked."), true);
                    }
                    Ok(id) => self.set_status(format!("Object {id} does not exist."), true),
                    Err(_) => self.set_status("Use Select followed by an object number.", true),
                }
                return;
            }
            "select" => {
                self.set_status("Use Select or Select <object id>.", true);
                return;
            }
            "place" if arguments.is_empty() => {
                self.copy_session = None;
                self.curve_draft = None;
                if self.selected_object_id.is_some() {
                    self.transform.translation_mm = [0.0; 3];
                }
                self.interaction_mode = InteractionMode::Place;
                self.clear_scene_selection();
                self.cancel_gumball_transform();
                self.analysis = None;
                self.preview_mesh = None;
                self.set_status(
                    format!(
                        "Place {} · click the viewport to add an object.",
                        self.kind.display_name()
                    ),
                    false,
                );
                return;
            }
            "copy" if arguments.is_empty() => {
                self.begin_interactive_copy();
                return;
            }
            "copy" if arguments.len() == 3 => {
                let parsed: Result<Vec<f64>, _> =
                    arguments.iter().map(|value| value.parse()).collect();
                match parsed {
                    Ok(values) if values.iter().all(|value| value.is_finite()) => {
                        self.duplicate_selected_scene_objects([values[0], values[1], values[2]]);
                    }
                    _ => self.set_status("Copy needs three finite offsets in millimetres.", true),
                }
                return;
            }
            "copy" => {
                self.set_status(
                    "Use Copy for base-point mode, Copy dx dy dz for an exact offset, or Ctrl+D for a quick copy.",
                    true,
                );
                return;
            }
            "move" if arguments.len() == 3 => {
                if self.selected_object_ids.is_empty() {
                    self.set_status("Select an object before using Move dx dy dz.", true);
                    return;
                }
                let parsed: Result<Vec<f64>, _> =
                    arguments.iter().map(|value| value.parse()).collect();
                match parsed {
                    Ok(values) if values.iter().all(|value| value.is_finite()) => {
                        let delta = [values[0], values[1], values[2]];
                        let moved_ids: BTreeSet<_> = self
                            .scene_objects
                            .iter()
                            .filter(|item| {
                                self.selected_object_ids.contains(&item.data.id)
                                    && item.is_selectable()
                            })
                            .map(|item| item.data.id)
                            .collect();
                        if moved_ids.is_empty() {
                            self.set_status("Selected objects are hidden or locked.", true);
                            return;
                        }
                        let count = moved_ids.len();
                        self.move_selected_scene_objects(delta);
                        self.record_scene_translation(&moved_ids, delta);
                        self.set_status(
                            format!(
                                "Moved {count} object(s) by {:.3}, {:.3}, {:.3} mm.",
                                delta[0], delta[1], delta[2],
                            ),
                            false,
                        );
                    }
                    _ => self.set_status("Move needs three finite distances in millimetres.", true),
                }
                return;
            }
            "move" => {
                self.set_status("Use Move dx dy dz after selecting an object.", true);
                return;
            }
            "rotate" if arguments.len() == 3 => {
                let parsed: Result<Vec<f64>, _> =
                    arguments.iter().map(|value| value.parse()).collect();
                match parsed {
                    Ok(values) if values.iter().all(|value| value.is_finite()) => {
                        match self.transform_selected_scene_objects(
                            [values[0], values[1], values[2]],
                            1.0,
                        ) {
                            Ok(count) => self.set_status(
                                format!(
                                    "Rotated {count} selected object(s) by {:.3}, {:.3}, {:.3}° around their shared center.",
                                    values[0], values[1], values[2]
                                ),
                                false,
                            ),
                            Err(error) => self.set_status(format!("Could not rotate selection: {error}"), true),
                        }
                    }
                    _ => self.set_status("Rotate needs three finite angles in degrees.", true),
                }
                return;
            }
            "rotate" => {
                self.set_status("Use Rotate x y z after selecting objects.", true);
                return;
            }
            "scale" if arguments.len() == 1 => {
                match arguments[0].parse::<f64>() {
                    Ok(factor) if factor.is_finite() && factor > 0.0 => {
                        match self.transform_selected_scene_objects([0.0; 3], factor) {
                            Ok(count) => self.set_status(
                                format!(
                                    "Scaled {count} selected object(s) by {factor:.4} around their shared center."
                                ),
                                false,
                            ),
                            Err(error) => self.set_status(format!("Could not scale selection: {error}"), true),
                        }
                    }
                    _ => self.set_status("Scale needs one finite positive factor.", true),
                }
                return;
            }
            "scale" => {
                self.set_status("Use Scale factor after selecting objects.", true);
                return;
            }
            "fit" | "zoomextents" | "zoom-extents" => {
                self.fit_viewports();
                self.set_status("Zoom extents · the whole scene is fitted in view.", false);
                return;
            }
            "top" => self.set_view(ViewPreset::Top, 0.0, 1.55),
            "front" => self.set_view(ViewPreset::Front, 0.0, 0.0),
            "right" => self.set_view(ViewPreset::Right, std::f32::consts::FRAC_PI_2, 0.0),
            "iso" | "isometric" | "perspective" => self.set_view(ViewPreset::Isometric, 0.65, 0.42),
            "shaded" | "shade" => self.wireframe = false,
            "wireframe" | "edges" => self.wireframe = true,
            "save" if arguments.is_empty() => {
                self.save_project();
                return;
            }
            _ => {
                if let Some((kind, parameter_text)) = tool_command(command) {
                    let parameter_words: Vec<_> = parameter_text.split_whitespace().collect();
                    if !parameter_words.is_empty()
                        && parameter_words.len() != kind.parameter_names().len()
                    {
                        self.set_status(
                            format!(
                                "{} expects {} dimension value(s) in millimetres.",
                                kind.display_name(),
                                kind.parameter_names().len()
                            ),
                            true,
                        );
                        return;
                    }
                    let parsed: Result<Vec<f64>, _> =
                        parameter_words.iter().map(|value| value.parse()).collect();
                    match parsed {
                        Ok(values)
                            if values.iter().all(|value| value.is_finite() && *value > 0.0) =>
                        {
                            self.select_tool_kind(kind);
                            for (target, value) in self.parameters_mm.iter_mut().zip(values) {
                                *target = value;
                            }
                            self.interaction_mode = InteractionMode::Place;
                            self.set_status(
                                format!(
                                    "Place {} · click the viewport to add it to the scene.",
                                    kind.display_name()
                                ),
                                false,
                            );
                        }
                        Ok(_) => self.set_status(
                            "Dimensions must be positive finite millimetre values.",
                            true,
                        ),
                        Err(_) => self.set_status(
                            "Could not read those dimensions. Enter numbers in millimetres.",
                            true,
                        ),
                    }
                    return;
                }
                self.set_status(
                    "Unknown command. Try a tool name, Rectangle, Select, Copy, Move, Rotate, Scale, Finish, Undo, Redo, Top, Fit, or Save.",
                    true,
                );
                return;
            }
        }
        if matches!(
            verb.as_str(),
            "top" | "front" | "right" | "iso" | "isometric" | "perspective"
        ) {
            self.set_status(format!("{} view", self.view_preset_label()), false);
        } else {
            self.set_status(
                if self.wireframe {
                    "Wireframe display"
                } else {
                    "Shaded display"
                },
                false,
            );
        }
    }

    fn set_view(&mut self, preset: ViewPreset, yaw: f32, elevation: f32) {
        let index = if self.viewport_layout == ViewportLayout::Four {
            match preset {
                ViewPreset::Top => 0,
                ViewPreset::Front => 1,
                ViewPreset::Right => 2,
                ViewPreset::Isometric => 3,
                ViewPreset::Custom => self.active_view,
            }
        } else {
            self.active_view
        };
        self.active_view = index;
        let state = &mut self.viewports[index];
        state.preset = preset;
        state.target_yaw = yaw;
        state.target_elevation = elevation;
        // Snap immediately to new view (Rhino behavior - view preset buttons reset view)
        state.yaw = yaw;
        state.elevation = elevation;
        state.zoom = 1.0;
        state.pan = Vec2::ZERO;
        state.target_zoom = 1.0;
        state.target_pan = Vec2::ZERO;
    }

    fn view_preset_label(&self) -> &'static str {
        view_name(self.viewports[self.active_view].preset)
    }

    fn fit_viewports(&mut self) {
        for state in &mut self.viewports {
            state.target_zoom = 1.0;
            state.target_pan = Vec2::ZERO;
        }
    }
}

fn view_name(preset: ViewPreset) -> &'static str {
    match preset {
        ViewPreset::Isometric => "Perspective",
        ViewPreset::Top => "Top",
        ViewPreset::Front => "Front",
        ViewPreset::Right => "Right",
        ViewPreset::Custom => "Perspective · Custom",
    }
}

fn tool_command(input: &str) -> Option<(PrimitiveKind, &str)> {
    let lowered = input.to_ascii_lowercase();
    for (_, kind) in available_tools() {
        for name in [kind.name(), kind.display_name()] {
            let name_lower = name.to_ascii_lowercase();
            let Some(tail) = lowered.strip_prefix(&name_lower) else {
                continue;
            };
            if tail.is_empty() || tail.starts_with(char::is_whitespace) {
                return Some((*kind, input[name.len()..].trim()));
            }
        }
    }
    None
}

fn load_recent_projects() -> Vec<PathBuf> {
    let Some(file) = recent_projects_file() else {
        return Vec::new();
    };
    let Ok(contents) = fs::read_to_string(file) else {
        return Vec::new();
    };
    let mut projects: Vec<PathBuf> = Vec::new();
    for path in contents.lines().map(PathBuf::from) {
        if path.is_file() && !projects.iter().any(|existing| same_path(existing, &path)) {
            projects.push(path);
        }
        if projects.len() == MAX_RECENT_PROJECTS {
            break;
        }
    }
    projects
}

fn available_tools() -> &'static [(&'static str, PrimitiveKind)] {
    use PrimitiveKind as K;
    &[
        ("Curves", K::PolylineCurve),
        ("Curves", K::LineCurve),
        ("Curves", K::OpenPolylineCurve),
        ("Curves", K::BezierCurve),
        ("Curves", K::ArcCurve),
        ("Curves", K::CircleCurve),
        ("Curves", K::EllipseCurve),
        ("Surfaces", K::PlanarSurface),
        ("Surfaces", K::PlanarCircleSurface),
        ("Surfaces", K::PlanarEllipseSurface),
        ("Surfaces", K::LineSurface),
        ("Surfaces", K::OpenPolylineSurface),
        ("Surfaces", K::BezierSurface),
        ("Surfaces", K::RevolvedBezierSurface),
        ("Surfaces", K::ArcSurface),
        ("Surfaces", K::RevolvedSurface),
        ("Solids", K::Box),
        ("Solids", K::Cylinder),
        ("Solids", K::Cone),
        ("Solids", K::TruncatedCone),
        ("Solids", K::Ellipsoid),
        ("Solids", K::Pipe),
        ("Solids", K::Sphere),
        ("Solids", K::Torus),
        ("Solids", K::RingBand),
        ("Jewelry", K::RoundBrilliant),
        ("Solids", K::ExtrudedPolygon),
        ("Solids", K::ExtrudedCircle),
        ("Solids", K::ExtrudedEllipse),
        ("Solids", K::RevolvedSolid),
    ]
}

fn store_recent_projects(projects: &[PathBuf]) -> io::Result<()> {
    let Some(file) = recent_projects_file() else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "application data folder is unavailable",
        ));
    };
    let folder = file.parent().expect("recent-project path has a parent");
    fs::create_dir_all(folder)?;
    let contents = projects
        .iter()
        .take(MAX_RECENT_PROJECTS)
        .map(|path| path.to_string_lossy())
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(file, contents)
}

fn recent_projects_file() -> Option<PathBuf> {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .map(|folder| folder.join("OpenJewelCAD").join("recent_projects.txt"))
}

fn same_path(left: &Path, right: &Path) -> bool {
    #[cfg(windows)]
    {
        left.to_string_lossy()
            .eq_ignore_ascii_case(&right.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        left == right
    }
}

fn scan_project_folder(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let mut projects = fs::read_dir(folder)?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            let is_project = path.is_file()
                && path
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("ojcad"));
            is_project.then_some(path)
        })
        .collect::<Vec<_>>();
    projects.sort_by_key(|path| file_name(path).to_lowercase());
    Ok(projects)
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn dimension_field(ui: &mut egui::Ui, name: &str, value: &mut f64) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(name);
        changed = ui.add(egui::DragValue::new(value).speed(0.1)).changed();
        ui.label("mm");
    });
    changed
}

fn angle_field(
    ui: &mut egui::Ui,
    name: &str,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
) -> bool {
    ui.horizontal(|ui| {
        ui.label(name);
        ui.add(
            egui::DragValue::new(value)
                .speed(1.0)
                .range(range)
                .suffix("°"),
        )
        .changed()
    })
    .inner
}

fn transform_field(ui: &mut egui::Ui, name: &str, value: &mut f64, unit: &str, speed: f64) -> bool {
    ui.horizontal(|ui| {
        ui.label(name);
        let value = if unit == "×" {
            ui.add(
                egui::DragValue::new(value)
                    .speed(speed)
                    .range(0.000001..=1_000_000.0),
            )
        } else {
            ui.add(egui::DragValue::new(value).speed(speed))
        };
        ui.label(unit);
        value.changed()
    })
    .inner
}

#[derive(Clone, Copy)]
struct ProjectedPoint {
    position: Pos2,
    depth: f32,
}

#[derive(Clone, Copy)]
struct SceneCamera {
    right: [f32; 3],
    up: [f32; 3],
    camera: [f32; 3],
    center_world: [f32; 2],
    center_screen: Pos2,
    scale: f32,
    yaw: f32,
    elevation: f32,
    preset: ViewPreset,
}

impl SceneCamera {
    fn project(self, point: [f32; 3]) -> ProjectedPoint {
        ProjectedPoint {
            position: Pos2::new(
                self.center_screen.x + (dot(point, self.right) - self.center_world[0]) * self.scale,
                self.center_screen.y - (dot(point, self.up) - self.center_world[1]) * self.scale,
            ),
            depth: dot(point, self.camera),
        }
    }

    fn workplane_point(self, pointer: Pos2) -> Option<[f64; 3]> {
        let sin_elevation = self.elevation.sin();
        if sin_elevation.abs() < 0.15 || self.scale <= f32::EPSILON {
            return None;
        }
        let horizontal = (pointer.x - self.center_screen.x) / self.scale + self.center_world[0];
        let vertical = -(pointer.y - self.center_screen.y) / self.scale + self.center_world[1];
        let depth = vertical / sin_elevation;
        let (sin_yaw, cos_yaw) = self.yaw.sin_cos();
        Some([
            (cos_yaw * horizontal - sin_yaw * depth) as f64,
            (sin_yaw * horizontal + cos_yaw * depth) as f64,
            0.0,
        ])
    }

    fn view_plane_point(self, pointer: Pos2) -> Option<[f64; 3]> {
        if self.scale <= f32::EPSILON {
            return None;
        }
        let horizontal = (pointer.x - self.center_screen.x) / self.scale + self.center_world[0];
        let vertical = -(pointer.y - self.center_screen.y) / self.scale + self.center_world[1];
        Some(std::array::from_fn(|axis| {
            f64::from(self.right[axis] * horizontal + self.up[axis] * vertical)
        }))
    }

    fn placement_point(self, pointer: Pos2) -> Option<[f64; 3]> {
        match self.preset {
            ViewPreset::Front | ViewPreset::Right | ViewPreset::Custom => {
                self.view_plane_point(pointer)
            }
            ViewPreset::Top | ViewPreset::Isometric => self.workplane_point(pointer),
        }
    }

    fn construction_plane_basis(self) -> ([f64; 3], [f64; 3]) {
        match self.preset {
            ViewPreset::Top | ViewPreset::Isometric => ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            ViewPreset::Front | ViewPreset::Right | ViewPreset::Custom => {
                (self.right.map(f64::from), self.up.map(f64::from))
            }
        }
    }

    fn snap_to_grid(self, point_mm: [f64; 3], spacing_mm: f64) -> [f64; 3] {
        if !spacing_mm.is_finite() || spacing_mm <= 0.0 {
            return point_mm;
        }
        let snap = |value: f64| (value / spacing_mm).round() * spacing_mm;
        match self.preset {
            ViewPreset::Top | ViewPreset::Isometric => {
                [snap(point_mm[0]), snap(point_mm[1]), point_mm[2]]
            }
            ViewPreset::Front => [snap(point_mm[0]), point_mm[1], snap(point_mm[2])],
            ViewPreset::Right => [point_mm[0], snap(point_mm[1]), snap(point_mm[2])],
            ViewPreset::Custom => {
                let point = point_mm.map(|value| value as f32);
                let right_coordinate = f64::from(dot(point, self.right));
                let up_coordinate = f64::from(dot(point, self.up));
                let normal_coordinate = f64::from(dot(point, self.camera));
                let right = self.right.map(f64::from);
                let up = self.up.map(f64::from);
                let normal = self.camera.map(f64::from);
                std::array::from_fn(|axis| {
                    right[axis] * snap(right_coordinate)
                        + up[axis] * snap(up_coordinate)
                        + normal[axis] * normal_coordinate
                })
            }
        }
    }

    fn construction_plane_coordinates(self, point_mm: [f64; 3]) -> [f64; 2] {
        match self.preset {
            ViewPreset::Top | ViewPreset::Isometric => [point_mm[0], point_mm[1]],
            ViewPreset::Front => [point_mm[0], point_mm[2]],
            ViewPreset::Right => [point_mm[1], point_mm[2]],
            ViewPreset::Custom => {
                let point = point_mm.map(|value| value as f32);
                [
                    f64::from(dot(point, self.right)),
                    f64::from(dot(point, self.up)),
                ]
            }
        }
    }

    fn construction_plane_point(self, coordinates_mm: [f64; 2]) -> [f32; 3] {
        match self.preset {
            ViewPreset::Top | ViewPreset::Isometric => {
                [coordinates_mm[0] as f32, coordinates_mm[1] as f32, 0.0]
            }
            ViewPreset::Front => [coordinates_mm[0] as f32, 0.0, coordinates_mm[1] as f32],
            ViewPreset::Right => [0.0, coordinates_mm[0] as f32, coordinates_mm[1] as f32],
            ViewPreset::Custom => std::array::from_fn(|axis| {
                self.right[axis] * coordinates_mm[0] as f32
                    + self.up[axis] * coordinates_mm[1] as f32
            }),
        }
    }

    fn workplane_delta(self, screen_delta: Vec2) -> Option<[f64; 3]> {
        let sin_elevation = self.elevation.sin();
        if sin_elevation.abs() < 0.15 || self.scale <= f32::EPSILON {
            return None;
        }
        let horizontal = screen_delta.x / self.scale;
        let vertical = -screen_delta.y / self.scale;
        let depth = vertical / sin_elevation;
        let (sin_yaw, cos_yaw) = self.yaw.sin_cos();
        Some([
            (cos_yaw * horizontal - sin_yaw * depth) as f64,
            (sin_yaw * horizontal + cos_yaw * depth) as f64,
            0.0,
        ])
    }

    fn view_plane_delta(self, screen_delta: Vec2) -> Option<[f64; 3]> {
        if self.scale <= f32::EPSILON {
            return None;
        }
        let horizontal = screen_delta.x / self.scale;
        let vertical = -screen_delta.y / self.scale;
        Some(std::array::from_fn(|axis| {
            f64::from(self.right[axis] * horizontal + self.up[axis] * vertical)
        }))
    }

    fn drag_delta(self, screen_delta: Vec2) -> Option<[f64; 3]> {
        match self.preset {
            ViewPreset::Front | ViewPreset::Right | ViewPreset::Custom => {
                self.view_plane_delta(screen_delta)
            }
            ViewPreset::Top | ViewPreset::Isometric => self.workplane_delta(screen_delta),
        }
    }

    fn drag_constraint_axes(self) -> Option<[bool; 3]> {
        match self.preset {
            ViewPreset::Top | ViewPreset::Isometric => Some([true, true, false]),
            ViewPreset::Front => Some([true, false, true]),
            ViewPreset::Right => Some([false, true, true]),
            ViewPreset::Custom => None,
        }
    }

    fn point_on_drag_plane(self, reference_mm: [f64; 3], point_mm: [f64; 3]) -> [f64; 3] {
        let reference = reference_mm.map(|value| value as f32);
        let point = point_mm.map(|value| value as f32);
        let depth_delta = f64::from(dot(reference, self.camera) - dot(point, self.camera));
        std::array::from_fn(|axis| point_mm[axis] + f64::from(self.camera[axis]) * depth_delta)
    }

    fn gumball_axis_segment(self, origin: [f32; 3], axis: usize) -> Option<(Pos2, Pos2)> {
        if axis >= 3 || self.scale <= f32::EPSILON {
            return None;
        }
        let start = self.project(origin).position;
        let mut endpoint = origin;
        endpoint[axis] += (58.0 / self.scale).clamp(1.0, 100_000.0);
        let end = self.project(endpoint).position;
        (start.distance(end) >= 18.0).then_some((start, end))
    }

    fn gumball_axis_delta(self, axis: usize, screen_delta: Vec2) -> Option<f64> {
        if axis >= 3 {
            return None;
        }
        let start = self.project([0.0; 3]).position;
        let mut endpoint = [0.0; 3];
        endpoint[axis] = 1.0;
        let axis_screen = self.project(endpoint).position - start;
        let length_squared = axis_screen.length_sq();
        if length_squared < 0.01 {
            return None;
        }
        Some(f64::from(screen_delta.dot(axis_screen) / length_squared))
    }

    fn gumball_plane_delta(
        self,
        axis_a: usize,
        axis_b: usize,
        screen_delta: Vec2,
    ) -> Option<[f64; 3]> {
        if axis_a >= 3 || axis_b >= 3 || axis_a == axis_b {
            return None;
        }
        let origin = self.project([0.0; 3]).position;
        let mut endpoint_a = [0.0; 3];
        let mut endpoint_b = [0.0; 3];
        endpoint_a[axis_a] = 1.0;
        endpoint_b[axis_b] = 1.0;
        let screen_a = self.project(endpoint_a).position - origin;
        let screen_b = self.project(endpoint_b).position - origin;
        let (amount_a, amount_b) = solve_screen_plane(screen_a, screen_b, screen_delta)?;
        let mut delta = [0.0; 3];
        delta[axis_a] = f64::from(amount_a);
        delta[axis_b] = f64::from(amount_b);
        Some(delta)
    }

    fn gumball_plane_coordinates(
        self,
        origin: [f32; 3],
        axis_a: usize,
        axis_b: usize,
        pointer: Pos2,
    ) -> Option<(f32, f32)> {
        if axis_a >= 3 || axis_b >= 3 || axis_a == axis_b || self.scale <= f32::EPSILON {
            return None;
        }
        let radius = (58.0 / self.scale).clamp(1.0, 100_000.0);
        let center = self.project(origin).position;
        let mut endpoint_a = origin;
        let mut endpoint_b = origin;
        endpoint_a[axis_a] += radius;
        endpoint_b[axis_b] += radius;
        let screen_a = self.project(endpoint_a).position - center;
        let screen_b = self.project(endpoint_b).position - center;
        if (screen_a.x * screen_b.y - screen_a.y * screen_b.x).abs() < 180.0 {
            return None;
        }
        solve_screen_plane(screen_a, screen_b, pointer - center)
    }

    fn gumball_plane_quad(
        self,
        origin: [f32; 3],
        axis_a: usize,
        axis_b: usize,
    ) -> Option<[Pos2; 4]> {
        if axis_a >= 3 || axis_b >= 3 || axis_a == axis_b || self.scale <= f32::EPSILON {
            return None;
        }
        let radius = (58.0 / self.scale).clamp(1.0, 100_000.0);
        let center = self.project(origin).position;
        let mut endpoint_a = origin;
        let mut endpoint_b = origin;
        endpoint_a[axis_a] += radius;
        endpoint_b[axis_b] += radius;
        let screen_a = self.project(endpoint_a).position - center;
        let screen_b = self.project(endpoint_b).position - center;
        let area = (screen_a.x * screen_b.y - screen_a.y * screen_b.x).abs();
        if area < 180.0 {
            return None;
        }
        let low = 0.36;
        let high = 0.64;
        Some([
            center + screen_a * low + screen_b * low,
            center + screen_a * high + screen_b * low,
            center + screen_a * high + screen_b * high,
            center + screen_a * low + screen_b * high,
        ])
    }

    fn gumball_scale_factor(self, axis: usize, screen_delta: Vec2) -> Option<f64> {
        let movement_mm = self.gumball_axis_delta(axis, screen_delta)?;
        let handle_length_mm = f64::from((58.0 / self.scale).clamp(1.0, 100_000.0));
        Some(
            (movement_mm / handle_length_mm * std::f64::consts::LN_2)
                .exp()
                .clamp(1e-4, 1e4),
        )
    }

    fn gumball_rotation_angle(self, origin: [f32; 3], axis: usize, pointer: Pos2) -> Option<f32> {
        let (u_axis, v_axis) = gumball_rotation_basis(axis)?;
        if self.scale <= f32::EPSILON {
            return None;
        }
        let radius = (58.0 / self.scale).clamp(1.0, 100_000.0);
        let center = self.project(origin).position;
        let mut u_point = origin;
        let mut v_point = origin;
        for coordinate in 0..3 {
            u_point[coordinate] += u_axis[coordinate] * radius;
            v_point[coordinate] += v_axis[coordinate] * radius;
        }
        let u = self.project(u_point).position - center;
        let v = self.project(v_point).position - center;
        let determinant = u.x * v.y - u.y * v.x;
        if determinant.abs() < 100.0 {
            return None;
        }
        let point = pointer - center;
        let coefficient_u = (point.x * v.y - point.y * v.x) / determinant;
        let coefficient_v = (u.x * point.y - u.y * point.x) / determinant;
        Some(coefficient_v.atan2(coefficient_u))
    }
}

fn snapped_placement_point(
    pointer: Pos2,
    camera: SceneCamera,
    objects: &[SceneItem],
    grid_snap_enabled: bool,
    object_snaps: ObjectSnapSettings,
    grid_spacing_mm: f64,
) -> Option<SnappedPoint> {
    let placement = camera.placement_point(pointer)?;
    if let Some(snapped) = nearest_object_snap(pointer, camera, objects, 12.0, None, object_snaps) {
        return Some(snapped);
    }
    if grid_snap_enabled {
        return Some(SnappedPoint {
            position_mm: camera.snap_to_grid(placement, grid_spacing_mm),
            kind: SnapKind::Grid,
        });
    }
    Some(SnappedPoint {
        position_mm: placement,
        kind: SnapKind::None,
    })
}

fn nearest_object_snap(
    pointer: Pos2,
    camera: SceneCamera,
    objects: &[SceneItem],
    tolerance_px: f32,
    excluded_ids: Option<&BTreeSet<u64>>,
    settings: ObjectSnapSettings,
) -> Option<SnappedPoint> {
    let mut nearest: Option<(f32, f32, [f32; 3], SnapKind)> = None;

    for item in objects {
        if !item.is_selectable() {
            continue;
        }
        if excluded_ids.is_some_and(|ids| ids.contains(&item.data.id)) {
            continue;
        }
        let kind = item.data.model.kind;
        let vertices: Vec<[f32; 3]> = match kind {
            PrimitiveKind::LineCurve
            | PrimitiveKind::OpenPolylineCurve
            | PrimitiveKind::BezierCurve
            | PrimitiveKind::ArcCurve => item
                .mesh
                .vertices
                .first()
                .copied()
                .into_iter()
                .chain(item.mesh.vertices.last().copied())
                .collect(),
            PrimitiveKind::PolylineCurve => item.mesh.vertices.clone(),
            _ => continue,
        };
        // Endpoint snapping
        if settings.endpoint {
            for vertex in &vertices {
                let projected = camera.project(*vertex);
                let distance = pointer.distance(projected.position);
                if distance <= tolerance_px {
                    let is_better = nearest.is_none_or(|(best_distance, best_depth, _, _)| {
                        distance < best_distance
                            || (distance == best_distance && projected.depth > best_depth)
                    });
                    if is_better {
                        nearest = Some((distance, projected.depth, *vertex, SnapKind::CurveVertex));
                    }
                }
            }
        }
        // Midpoint snapping for lines, polylines, arcs, Bezier
        if settings.midpoint && matches!(kind, PrimitiveKind::LineCurve | PrimitiveKind::OpenPolylineCurve | PrimitiveKind::ArcCurve | PrimitiveKind::BezierCurve) {
            let segments = if kind == PrimitiveKind::LineCurve || kind == PrimitiveKind::ArcCurve {
                1
            } else {
                vertices.len().saturating_sub(1)
            };
            for i in 0..segments {
                let v0 = vertices[i];
                let v1 = vertices[i + 1];
                let mid = [(v0[0] + v1[0]) * 0.5, (v0[1] + v1[1]) * 0.5, (v0[2] + v1[2]) * 0.5];
                let projected = camera.project(mid);
                let distance = pointer.distance(projected.position);
                if distance <= tolerance_px {
                    let is_better = nearest.is_none_or(|(best_distance, best_depth, _, _)| {
                        distance < best_distance
                            || (distance == best_distance && projected.depth > best_depth)
                    });
                    if is_better {
                        nearest = Some((distance, projected.depth, mid, SnapKind::CurveMidpoint));
                    }
                }
            }
        }
        // Center snapping for circles, ellipses, arcs
        if settings.center && matches!(kind, PrimitiveKind::CircleCurve | PrimitiveKind::EllipseCurve | PrimitiveKind::ArcCurve) {
            if let Some(center) = item.mesh.vertices.first().copied() {
                let projected = camera.project(center);
                let distance = pointer.distance(projected.position);
                if distance <= tolerance_px {
                    let is_better = nearest.is_none_or(|(best_distance, best_depth, _, _)| {
                        distance < best_distance
                            || (distance == best_distance && projected.depth > best_depth)
                    });
                    if is_better {
                        nearest = Some((distance, projected.depth, center, SnapKind::CurveCenter));
                    }
                }
            }
        }
        // Edge snapping - find nearest point on any edge
        if settings.midpoint { // Reuse midpoint setting for edge snapping
            for face in &item.mesh.faces {
                if face.indices.len() < 3 {
                    continue;
                }
                let indices = &face.indices;
                for i in 0..indices.len() {
                    let i0 = indices[i];
                    let i1 = indices[(i + 1) % indices.len()];
                    if i0 >= item.mesh.vertices.len() || i1 >= item.mesh.vertices.len() {
                        continue;
                    }
                    let v0 = item.mesh.vertices[i0];
                    let v1 = item.mesh.vertices[i1];
                    let p0 = camera.project(v0).position;
                    let p1 = camera.project(v1).position;
                    // Find closest point on segment to pointer
                    let seg = p1 - p0;
                    let seg_len2 = seg.length_sq();
                    if seg_len2 < 1e-6 {
                        continue;
                    }
                    let t = ((pointer - p0).dot(seg) / seg_len2).clamp(0.0, 1.0);
                    let closest = p0 + seg * t;
                    let distance = pointer.distance(closest);
                    let p0_3d = v0;
                    let p1_3d = v1;
                    let closest_3d = [
                        p0_3d[0] + (p1_3d[0] - p0_3d[0]) * t as f32,
                        p0_3d[1] + (p1_3d[1] - p0_3d[1]) * t as f32,
                        p0_3d[2] + (p1_3d[2] - p0_3d[2]) * t as f32,
                    ];
                    let closest_depth = camera.project(closest_3d).depth;
                    if distance <= tolerance_px {
                        let is_better = nearest.is_none_or(|(best_distance, best_depth, _, _)| {
                            distance < best_distance
                                || (distance == best_distance && closest_depth > best_depth)
                        });
                        if is_better {
                            nearest = Some((distance, closest_depth, closest_3d, SnapKind::CurveEdge));
                        }
                    }
                }
            }
        }
    }
    nearest.map(|(_, _, point, kind)| SnappedPoint {
        position_mm: point.map(f64::from),
        kind,
    })
}

fn snapped_transform_delta(
    anchor_mm: [f64; 3],
    raw_delta_mm: [f64; 3],
    camera: SceneCamera,
    objects: &[SceneItem],
    selected_ids: &BTreeSet<u64>,
    grid_snap_enabled: bool,
    object_snaps: ObjectSnapSettings,
    grid_spacing_mm: f64,
    constrained_axes: Option<[bool; 3]>,
) -> ([f64; 3], SnapKind) {
    let candidate_mm = std::array::from_fn(|axis| anchor_mm[axis] + raw_delta_mm[axis]);
    if object_snaps.endpoint || object_snaps.midpoint || object_snaps.center {
        let candidate_screen = camera
            .project(candidate_mm.map(|value| value as f32))
            .position;
        if let Some(snapped) = nearest_object_snap(
            candidate_screen,
            camera,
            objects,
            12.0,
            Some(selected_ids),
            object_snaps,
        ) {
            let snapped_mm = if let Some(constrained_axes) = constrained_axes {
                std::array::from_fn(|axis| {
                    if constrained_axes[axis] {
                        snapped.position_mm[axis]
                    } else {
                        candidate_mm[axis]
                    }
                })
            } else {
                camera.point_on_drag_plane(candidate_mm, snapped.position_mm)
            };
            return (
                std::array::from_fn(|axis| snapped_mm[axis] - anchor_mm[axis]),
                snapped.kind,
            );
        }
    }
    if grid_snap_enabled {
        let snapped_mm = if let Some(constrained_axes) = constrained_axes {
            if !grid_spacing_mm.is_finite() || grid_spacing_mm <= 0.0 {
                candidate_mm
            } else {
                std::array::from_fn(|axis| {
                    if constrained_axes[axis] {
                        (candidate_mm[axis] / grid_spacing_mm).round() * grid_spacing_mm
                    } else {
                        candidate_mm[axis]
                    }
                })
            }
        } else {
            camera.snap_to_grid(candidate_mm, grid_spacing_mm)
        };
        return (
            std::array::from_fn(|axis| snapped_mm[axis] - anchor_mm[axis]),
            SnapKind::Grid,
        );
    }
    (raw_delta_mm, SnapKind::None)
}

#[derive(Clone)]
struct PreviewFace {
    indices: Vec<usize>,
    normal: [f32; 3],
}

#[derive(Clone)]
struct PreviewMesh {
    vertices: Vec<[f32; 3]>,
    faces: Vec<PreviewFace>,
}

impl PreviewMesh {
    fn from_occt(mesh: TriangleMesh) -> Result<Self, Box<dyn Error>> {
        if mesh.vertices_mm.is_empty() || mesh.triangles.is_empty() {
            return Err("OCCT returned an empty preview mesh".into());
        }
        let vertices: Vec<[f32; 3]> = mesh
            .vertices_mm
            .iter()
            .map(|point| point.map(|coordinate| coordinate as f32))
            .collect();
        if vertices
            .iter()
            .flatten()
            .any(|coordinate| !coordinate.is_finite())
        {
            return Err("OCCT mesh contains a non-finite vertex".into());
        }
        let mut faces = Vec::with_capacity(mesh.triangles.len());
        for triangle in mesh.triangles {
            let indices = triangle.map(|index| index as usize);
            if indices.iter().any(|index| *index >= vertices.len()) {
                return Err("OCCT mesh contains an invalid triangle index".into());
            }
            let a = vertices[indices[0]];
            let b = vertices[indices[1]];
            let c = vertices[indices[2]];
            let ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let ac = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
            let normal = [
                ab[1] * ac[2] - ab[2] * ac[1],
                ab[2] * ac[0] - ab[0] * ac[2],
                ab[0] * ac[1] - ab[1] * ac[0],
            ];
            faces.push(PreviewFace {
                indices: indices.to_vec(),
                normal: normalize(normal),
            });
        }
        Ok(Self { vertices, faces })
    }
}

fn scene_camera(
    rect: egui::Rect,
    objects: &[SceneItem],
    state: ViewportCameraState,
) -> SceneCamera {
    let (sin_yaw, cos_yaw) = state.yaw.sin_cos();
    let (sin_elevation, cos_elevation) = state.elevation.sin_cos();
    let right = [cos_yaw, sin_yaw, 0.0];
    let up = [
        -sin_yaw * sin_elevation,
        cos_yaw * sin_elevation,
        cos_elevation,
    ];
    let camera = [
        sin_yaw * cos_elevation,
        -cos_yaw * cos_elevation,
        sin_elevation,
    ];
    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for point in objects
        .iter()
        .filter(|item| item.is_visible())
        .flat_map(|item| item.mesh.vertices.iter())
    {
        let x = dot(*point, right);
        let y = dot(*point, up);
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_y = min_y.min(y);
        max_y = max_y.max(y);
    }
    if !min_x.is_finite() {
        min_x = -10.0;
        max_x = 10.0;
        min_y = -10.0;
        max_y = 10.0;
    }
    let padding = 24.0_f32.min(rect.width() * 0.1).min(rect.height() * 0.1);
    let available_width = (rect.width() - padding * 2.0).max(1.0);
    let available_height = (rect.height() - padding * 2.0).max(1.0);
    let model_width = (max_x - min_x).max(1.0);
    let model_height = (max_y - min_y).max(1.0);
    let scale = (available_width / model_width).min(available_height / model_height)
        * state.zoom.clamp(0.4, 1.6);
    SceneCamera {
        right,
        up,
        camera,
        center_world: [(min_x + max_x) * 0.5, (min_y + max_y) * 0.5],
        center_screen: rect.center()
            + Vec2::new(
                state.pan.x.clamp(-rect.width() * 0.4, rect.width() * 0.4),
                state.pan.y.clamp(-rect.height() * 0.4, rect.height() * 0.4),
            ),
        scale,
        yaw: state.yaw,
        elevation: state.elevation,
        preset: state.preset,
    }
}

type RotationMatrix = [[f64; 3]; 3];

fn transform_about_world_pivot(
    mut transform: TransformParams,
    pivot_world_mm: [f64; 3],
    rotation_delta_deg: [f64; 3],
    scale_factor: f64,
) -> Result<TransformParams, Box<dyn Error>> {
    let mirror_sign = transform
        .mirror_axes
        .map(|mirrored| if mirrored { -1.0 } else { 1.0 });
    let pivot_before_mirror: [f64; 3] =
        std::array::from_fn(|axis| pivot_world_mm[axis] * mirror_sign[axis]);
    let delta = rotation_matrix_from_euler(rotation_delta_deg);
    let delta_before_mirror = std::array::from_fn(|row| {
        std::array::from_fn(|column| delta[row][column] * mirror_sign[row] * mirror_sign[column])
    });
    let current = rotation_matrix_from_euler(transform.rotation_deg);
    let composed = multiply_rotation_matrices(delta_before_mirror, current);
    let relative_translation = std::array::from_fn(|axis| {
        (transform.translation_mm[axis] - pivot_before_mirror[axis]) * scale_factor
    });
    let rotated_translation = apply_rotation_matrix(delta_before_mirror, relative_translation);
    transform.translation_mm =
        std::array::from_fn(|axis| pivot_before_mirror[axis] + rotated_translation[axis]);
    if rotation_delta_deg.iter().any(|angle| *angle != 0.0) {
        transform.rotation_deg = euler_from_rotation_matrix(composed);
    }
    transform.uniform_scale *= scale_factor;
    transform.validate()
}

fn rotation_matrix_from_euler(rotation_deg: [f64; 3]) -> RotationMatrix {
    let [x, y, z] = rotation_deg.map(f64::to_radians);
    let (sin_x, cos_x) = x.sin_cos();
    let (sin_y, cos_y) = y.sin_cos();
    let (sin_z, cos_z) = z.sin_cos();
    [
        [
            cos_z * cos_y,
            cos_z * sin_y * sin_x - sin_z * cos_x,
            cos_z * sin_y * cos_x + sin_z * sin_x,
        ],
        [
            sin_z * cos_y,
            sin_z * sin_y * sin_x + cos_z * cos_x,
            sin_z * sin_y * cos_x - cos_z * sin_x,
        ],
        [-sin_y, cos_y * sin_x, cos_y * cos_x],
    ]
}

fn multiply_rotation_matrices(left: RotationMatrix, right: RotationMatrix) -> RotationMatrix {
    std::array::from_fn(|row| {
        std::array::from_fn(|column| {
            (0..3)
                .map(|inner| left[row][inner] * right[inner][column])
                .sum()
        })
    })
}

fn apply_rotation_matrix(matrix: RotationMatrix, point: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|row| {
        matrix[row][0] * point[0] + matrix[row][1] * point[1] + matrix[row][2] * point[2]
    })
}

fn transform_world_point(
    point_mm: [f64; 3],
    pivot_mm: [f64; 3],
    rotation: RotationMatrix,
    scale_factor: f64,
) -> [f64; 3] {
    let relative = std::array::from_fn(|axis| point_mm[axis] - pivot_mm[axis]);
    let rotated = apply_rotation_matrix(rotation, relative);
    std::array::from_fn(|axis| pivot_mm[axis] + rotated[axis] * scale_factor)
}

fn transform_bounds(
    bounds_mm: [f64; 6],
    pivot_mm: [f64; 3],
    rotation: RotationMatrix,
    scale_factor: f64,
) -> [f64; 6] {
    let mut result = [
        f64::INFINITY,
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for corner in 0..8 {
        let point = std::array::from_fn(|axis| {
            if corner & (1 << axis) == 0 {
                bounds_mm[axis]
            } else {
                bounds_mm[axis + 3]
            }
        });
        let transformed = transform_world_point(point, pivot_mm, rotation, scale_factor);
        for axis in 0..3 {
            result[axis] = result[axis].min(transformed[axis]);
            result[axis + 3] = result[axis + 3].max(transformed[axis]);
        }
    }
    result
}

fn euler_from_rotation_matrix(matrix: RotationMatrix) -> [f64; 3] {
    let y = (-matrix[2][0]).clamp(-1.0, 1.0).asin();
    let cosine_y = y.cos();
    let (x, z) = if cosine_y.abs() > 1e-8 {
        (
            matrix[2][1].atan2(matrix[2][2]),
            matrix[1][0].atan2(matrix[0][0]),
        )
    } else {
        ((-matrix[1][2]).atan2(matrix[1][1]), 0.0)
    };
    [x.to_degrees(), y.to_degrees(), z.to_degrees()]
}

fn dot_f64(left: [f64; 3], right: [f64; 3]) -> f64 {
    left[0] * right[0] + left[1] * right[1] + left[2] * right[2]
}

fn curve_model_from_draft(draft: &CurveDraft) -> Result<PrimitiveModel, Box<dyn Error>> {
    if !draft.can_finish() {
        return Err("curve draft does not have enough distinct points".into());
    }
    let origin = draft.points_mm[0];
    let local_points: Vec<[f64; 2]> = draft
        .points_mm
        .iter()
        .map(|point| {
            let relative = std::array::from_fn(|axis| point[axis] - origin[axis]);
            [
                dot_f64(relative, draft.plane_right),
                dot_f64(relative, draft.plane_up),
            ]
        })
        .collect();
    let transform_for_basis = |right: [f64; 3], up: [f64; 3]| {
        let normal = [
            right[1] * up[2] - right[2] * up[1],
            right[2] * up[0] - right[0] * up[2],
            right[0] * up[1] - right[1] * up[0],
        ];
        let rotation = std::array::from_fn(|row| [right[row], up[row], normal[row]]);
        TransformParams {
            translation_mm: origin,
            rotation_deg: euler_from_rotation_matrix(rotation),
            ..TransformParams::IDENTITY
        }
    };
    let plane_transform = transform_for_basis(draft.plane_right, draft.plane_up);
    match draft.kind {
        PrimitiveKind::CircleCurve => {
            let radius_mm = local_points[1][0].hypot(local_points[1][1]);
            PrimitiveModel::new(draft.kind, [radius_mm, 0.0, 0.0])?.with_transform(plane_transform)
        }
        PrimitiveKind::EllipseCurve => {
            let (radius_x, radius_y, axis_u, axis_v) = draft
                .ellipse_axes()
                .ok_or("ellipse needs non-zero major and minor radii")?;
            let right = std::array::from_fn(|axis| {
                draft.plane_right[axis] * axis_u[0] + draft.plane_up[axis] * axis_u[1]
            });
            let up = std::array::from_fn(|axis| {
                draft.plane_right[axis] * axis_v[0] + draft.plane_up[axis] * axis_v[1]
            });
            PrimitiveModel::new(draft.kind, [radius_x, radius_y, 0.0])?
                .with_transform(transform_for_basis(right, up))
        }
        PrimitiveKind::ArcCurve => {
            let (radius, arc) = draft
                .arc_geometry()
                .ok_or("arc needs a valid radius and sweep")?;
            PrimitiveModel::new(draft.kind, [radius, 0.0, 0.0])?
                .with_transform(plane_transform)?
                .with_arc(Some(arc))
        }
        PrimitiveKind::LineCurve
        | PrimitiveKind::OpenPolylineCurve
        | PrimitiveKind::PolylineCurve => {
            let model =
                PrimitiveModel::new(draft.kind, [0.0; 3])?.with_transform(plane_transform)?;
            match draft.kind {
                PrimitiveKind::LineCurve => {
                    let line = LineFeature::new(local_points[0], local_points[1])?;
                    model.with_line(Some(line))
                }
                PrimitiveKind::OpenPolylineCurve => {
                    let polyline = OpenPolylineFeature::from_points(&local_points)?;
                    model.with_open_polyline(Some(polyline))
                }
                PrimitiveKind::PolylineCurve => {
                    let profile_points = if draft.drawing_mode == CurveDrawingMode::Rectangle {
                        draft
                            .rectangle_profile_points()
                            .ok_or("rectangle needs non-zero width and height")?
                            .to_vec()
                    } else {
                        local_points
                    };
                    let profile = PolygonProfile::from_points(&profile_points)?;
                    model.with_profile(profile)
                }
                _ => unreachable!(),
            }
        }
        _ => Err("this curve tool does not support viewport point drawing".into()),
    }
}

fn translate_scene_item(item: &mut SceneItem, delta_mm: [f64; 3]) -> bool {
    if delta_mm.iter().all(|delta| delta.abs() <= f64::EPSILON) {
        return false;
    }
    for axis in 0..3 {
        let model_delta = if item.data.model.transform.mirror_axes[axis] {
            -delta_mm[axis]
        } else {
            delta_mm[axis]
        };
        item.data.model.transform.translation_mm[axis] += model_delta;
    }
    for point in &mut item.mesh.vertices {
        for axis in 0..3 {
            point[axis] += delta_mm[axis] as f32;
        }
    }
    if let Some(analysis) = &mut item.analysis {
        for axis in 0..3 {
            analysis.bounds_mm[axis] += delta_mm[axis];
            analysis.bounds_mm[axis + 3] += delta_mm[axis];
            analysis.center_of_mass_mm[axis] += delta_mm[axis];
        }
    }
    true
}

fn translate_scene_items(
    items: &mut [SceneItem],
    selected_ids: &BTreeSet<u64>,
    delta_mm: [f64; 3],
) -> usize {
    let mut moved = 0;
    for item in items {
        if selected_ids.contains(&item.data.id) && translate_scene_item(item, delta_mm) {
            moved += 1;
        }
    }
    moved
}

fn scene_selection_origin(objects: &[SceneItem], selected_ids: &BTreeSet<u64>) -> Option<[f32; 3]> {
    let mut center = [0.0; 3];
    let mut count = 0usize;
    for item in objects
        .iter()
        .filter(|item| selected_ids.contains(&item.data.id))
    {
        let transform = item.data.model.transform;
        for (axis, coordinate) in transform.translation_mm.into_iter().enumerate() {
            let world_coordinate = if transform.mirror_axes[axis] {
                -coordinate
            } else {
                coordinate
            };
            center[axis] += world_coordinate as f32;
        }
        count += 1;
    }
    (count > 0).then(|| center.map(|coordinate| coordinate / count as f32))
}

fn gumball_axis_label(axis: usize) -> &'static str {
    ["X", "Y", "Z"].get(axis).copied().unwrap_or("?")
}

fn solve_screen_plane(axis_a: Vec2, axis_b: Vec2, screen_delta: Vec2) -> Option<(f32, f32)> {
    let determinant = axis_a.x * axis_b.y - axis_a.y * axis_b.x;
    let area_limit = axis_a.length() * axis_b.length();
    if area_limit <= f32::EPSILON || determinant.abs() / area_limit < 0.12 {
        return None;
    }
    Some((
        (screen_delta.x * axis_b.y - screen_delta.y * axis_b.x) / determinant,
        (axis_a.x * screen_delta.y - axis_a.y * screen_delta.x) / determinant,
    ))
}

fn gumball_plane_at(
    camera: SceneCamera,
    origin: [f32; 3],
    pointer: Pos2,
) -> Option<(usize, usize)> {
    const PLANES: [(usize, usize); 3] = [(0, 1), (0, 2), (1, 2)];
    PLANES
        .into_iter()
        .filter_map(|(axis_a, axis_b)| {
            let (coordinate_a, coordinate_b) =
                camera.gumball_plane_coordinates(origin, axis_a, axis_b, pointer)?;
            (0.36..=0.64).contains(&coordinate_a).then_some(())?;
            (0.36..=0.64).contains(&coordinate_b).then_some(())?;
            let center_distance = (coordinate_a - 0.5).powi(2) + (coordinate_b - 0.5).powi(2);
            Some(((axis_a, axis_b), center_distance))
        })
        .min_by(|left, right| left.1.total_cmp(&right.1))
        .map(|(plane, _)| plane)
}

fn gumball_plane_label(axis_a: usize, axis_b: usize) -> String {
    format!(
        "{}{}",
        gumball_axis_label(axis_a),
        gumball_axis_label(axis_b)
    )
}

fn gumball_axis_color(axis: usize) -> Color32 {
    match axis {
        0 => Color32::from_rgb(180, 255, 100),
        1 => Color32::from_rgb(100, 255, 180),
        _ => Color32::from_rgb(60, 255, 255),
    }
}

fn gumball_axis_at(camera: SceneCamera, origin: [f32; 3], pointer: Pos2) -> Option<usize> {
    (0..3)
        .filter_map(|axis| {
            let (start, end) = camera.gumball_axis_segment(origin, axis)?;
            let hit_start = start + (end - start).normalized() * 10.0;
            let distance = distance_to_segment(pointer, hit_start, end);
            (distance <= 9.0).then_some((axis, distance))
        })
        .min_by(|left, right| left.1.total_cmp(&right.1))
        .map(|(axis, _)| axis)
}

fn gumball_rotation_basis(axis: usize) -> Option<([f32; 3], [f32; 3])> {
    match axis {
        0 => Some(([0.0, 1.0, 0.0], [0.0, 0.0, 1.0])),
        1 => Some(([0.0, 0.0, 1.0], [1.0, 0.0, 0.0])),
        2 => Some(([1.0, 0.0, 0.0], [0.0, 1.0, 0.0])),
        _ => None,
    }
}

fn gumball_rotation_ring_points(
    camera: SceneCamera,
    origin: [f32; 3],
    axis: usize,
    segments: usize,
) -> Option<Vec<Pos2>> {
    let (u_axis, v_axis) = gumball_rotation_basis(axis)?;
    if camera.scale <= f32::EPSILON || segments < 3 {
        return None;
    }
    let radius = (58.0 / camera.scale).clamp(1.0, 100_000.0);
    let points: Vec<_> = (0..segments)
        .map(|index| {
            let angle = std::f32::consts::TAU * index as f32 / segments as f32;
            let mut point = origin;
            for coordinate in 0..3 {
                point[coordinate] +=
                    radius * (u_axis[coordinate] * angle.cos() + v_axis[coordinate] * angle.sin());
            }
            camera.project(point).position
        })
        .collect();
    let Some(first) = points.first() else {
        return None;
    };
    let second = points[segments / 4];
    let third = points[segments / 2];
    ((second.x - first.x) * (third.y - first.y) - (second.y - first.y) * (third.x - first.x))
        .abs()
        .gt(&100.0)
        .then_some(points)
}

fn gumball_handle_at(
    camera: SceneCamera,
    origin: [f32; 3],
    mode: GumballMode,
    pointer: Pos2,
) -> Option<GumballHandle> {
    match mode {
        GumballMode::Move => gumball_plane_at(camera, origin, pointer)
            .map(|(axis_a, axis_b)| GumballHandle::MovePlane(axis_a, axis_b))
            .or_else(|| gumball_axis_at(camera, origin, pointer).map(GumballHandle::MoveAxis)),
        GumballMode::Scale => {
            gumball_axis_at(camera, origin, pointer).map(GumballHandle::ScaleAxis)
        }
        GumballMode::Rotate => (0..3)
            .filter_map(|axis| {
                let points = gumball_rotation_ring_points(camera, origin, axis, 64)?;
                let distance = (0..points.len())
                    .map(|index| {
                        distance_to_segment(
                            pointer,
                            points[index],
                            points[(index + 1) % points.len()],
                        )
                    })
                    .fold(f32::INFINITY, f32::min);
                (distance <= 8.0).then_some((axis, distance))
            })
            .min_by(|left, right| left.1.total_cmp(&right.1))
            .map(|(axis, _)| GumballHandle::RotateAxis(axis)),
    }
}

fn draw_gumball(painter: &egui::Painter, camera: SceneCamera, origin: [f32; 3], mode: GumballMode) {
    let center = camera.project(origin).position;
    match mode {
        GumballMode::Move | GumballMode::Scale => {
            if mode == GumballMode::Move {
                for (axis_a, axis_b) in [(0, 1), (0, 2), (1, 2)] {
                    let Some(points) = camera.gumball_plane_quad(origin, axis_a, axis_b) else {
                        continue;
                    };
                    painter.add(egui::Shape::convex_polygon(
                        points.to_vec(),
                        Color32::from_rgba_unmultiplied(0, 180, 40, 54),
                        Stroke::new(1.0, Color32::from_rgba_unmultiplied(0, 255, 100, 180)),
                    ));
                }
            }
            for axis in 0..3 {
                let Some((start, end)) = camera.gumball_axis_segment(origin, axis) else {
                    continue;
                };
                let color = gumball_axis_color(axis);
                painter.line_segment([start, end], Stroke::new(3.0, color));
                if mode == GumballMode::Scale {
                    painter.rect_filled(
                        egui::Rect::from_center_size(end, Vec2::splat(9.0)),
                        egui::CornerRadius::same(2),
                        color,
                    );
                } else {
                    painter.circle_filled(end, 4.5, color);
                }
                let direction = (end - start).normalized();
                painter.text(
                    end + direction * 12.0,
                    egui::Align2::CENTER_CENTER,
                    gumball_axis_label(axis),
                    egui::FontId::proportional(12.0),
                    color,
                );
            }
        }
        GumballMode::Rotate => {
            for axis in 0..3 {
                let Some(points) = gumball_rotation_ring_points(camera, origin, axis, 64) else {
                    continue;
                };
                let color = gumball_axis_color(axis);
                for index in 0..points.len() {
                    painter.line_segment(
                        [points[index], points[(index + 1) % points.len()]],
                        Stroke::new(2.0, color),
                    );
                }
                let label_position = points[0];
                painter.text(
                    label_position,
                    egui::Align2::CENTER_CENTER,
                    gumball_axis_label(axis),
                    egui::FontId::proportional(11.0),
                    color,
                );
            }
        }
    }
    painter.circle_filled(center, 5.5, Color32::WHITE);
    painter.circle_stroke(center, 7.0, Stroke::new(1.5, Color32::from_rgb(0, 20, 0)));
}

fn select_scene_objects_in_rect(
    objects: &[SceneItem],
    camera: SceneCamera,
    selection: egui::Rect,
    window_select: bool,
) -> Vec<u64> {
    objects
        .iter()
        .filter_map(|item| {
            if !item.is_selectable() {
                return None;
            }
            let projected: Vec<_> = item
                .mesh
                .vertices
                .iter()
                .map(|point| camera.project(*point))
                .collect();
            if projected.is_empty() {
                return None;
            }
            let (min, max) = projected.iter().fold(
                (
                    Pos2::new(f32::INFINITY, f32::INFINITY),
                    Pos2::new(f32::NEG_INFINITY, f32::NEG_INFINITY),
                ),
                |(min, max), point| {
                    (
                        Pos2::new(min.x.min(point.position.x), min.y.min(point.position.y)),
                        Pos2::new(max.x.max(point.position.x), max.y.max(point.position.y)),
                    )
                },
            );
            let bounds = egui::Rect::from_min_max(min, max).expand(2.0);
            let selected = if window_select {
                selection.contains_rect(bounds)
            } else {
                selection.intersects(bounds) && item_crosses_selection(item, &projected, selection)
            };
            selected.then_some(item.data.id)
        })
        .collect()
}

fn draw_selection_marquee(painter: &egui::Painter, start: Pos2, end: Pos2) {
    let rect = egui::Rect::from_two_pos(start, end);
    let window_select = end.x >= start.x;
    let (fill, stroke) = if window_select {
        (
            Color32::from_rgba_unmultiplied(0, 180, 50, 40),
            Color32::from_rgb(0, 220, 60),
        )
    } else {
        (
            Color32::from_rgba_unmultiplied(0, 200, 70, 40),
            Color32::from_rgb(0, 255, 100),
        )
    };
    painter.rect_filled(rect, egui::CornerRadius::ZERO, fill);
    painter.rect_stroke(
        rect,
        egui::CornerRadius::ZERO,
        Stroke::new(1.5, stroke),
        egui::StrokeKind::Inside,
    );
}

fn item_crosses_selection(
    item: &SceneItem,
    projected: &[ProjectedPoint],
    selection: egui::Rect,
) -> bool {
    if projected
        .iter()
        .any(|point| selection.contains(point.position))
    {
        return true;
    }
    if item.mesh.faces.is_empty() {
        let kind = item.data.model.kind;
        let closed = !matches!(
            kind,
            PrimitiveKind::LineCurve
                | PrimitiveKind::OpenPolylineCurve
                | PrimitiveKind::BezierCurve
                | PrimitiveKind::ArcCurve
        );
        let segments = if closed {
            projected.len()
        } else {
            projected.len().saturating_sub(1)
        };
        return (0..segments).any(|index| {
            !projected.is_empty()
                && segment_intersects_rect(
                    projected[index].position,
                    projected[(index + 1) % projected.len()].position,
                    selection,
                )
        });
    }

    let corners = [
        selection.left_top(),
        selection.right_top(),
        selection.left_bottom(),
        selection.right_bottom(),
    ];
    item.mesh.faces.iter().any(|face| {
        if face.indices.len() < 3 || face.indices.iter().any(|index| *index >= projected.len()) {
            return false;
        }
        let polygon: Vec<_> = face.indices.iter().map(|index| projected[*index]).collect();
        for index in 1..polygon.len() - 1 {
            let triangle = [polygon[0], polygon[index], polygon[index + 1]];
            if corners.iter().any(|corner| {
                point_in_triangle_depth(*corner, triangle[0], triangle[1], triangle[2]).is_some()
            }) {
                return true;
            }
            for edge in 0..3 {
                if segment_intersects_rect(
                    triangle[edge].position,
                    triangle[(edge + 1) % 3].position,
                    selection,
                ) {
                    return true;
                }
            }
        }
        false
    })
}

fn segment_intersects_rect(start: Pos2, end: Pos2, rect: egui::Rect) -> bool {
    if rect.contains(start) || rect.contains(end) {
        return true;
    }
    let delta = end - start;
    let mut lower = 0.0_f32;
    let mut upper = 1.0_f32;
    for (p, q) in [
        (-delta.x, start.x - rect.left()),
        (delta.x, rect.right() - start.x),
        (-delta.y, start.y - rect.top()),
        (delta.y, rect.bottom() - start.y),
    ] {
        if p.abs() <= f32::EPSILON {
            if q < 0.0 {
                return false;
            }
            continue;
        }
        let fraction = q / p;
        if p < 0.0 {
            lower = lower.max(fraction);
        } else {
            upper = upper.min(fraction);
        }
        if lower > upper {
            return false;
        }
    }
    true
}

fn draw_construction_grid(
    painter: &egui::Painter,
    rect: egui::Rect,
    camera: SceneCamera,
    snap_spacing_mm: Option<f64>,
) {
    let corners = [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
    ];
    let Some(plane_corners) = corners
        .into_iter()
        .map(|corner| {
            camera
                .placement_point(corner)
                .map(|point| camera.construction_plane_coordinates(point))
        })
        .collect::<Option<Vec<_>>>()
    else {
        return;
    };
    let low = std::array::from_fn::<_, 2, _>(|axis| {
        plane_corners
            .iter()
            .map(|point| point[axis])
            .fold(f64::INFINITY, f64::min)
    });
    let high = std::array::from_fn::<_, 2, _>(|axis| {
        plane_corners
            .iter()
            .map(|point| point[axis])
            .fold(f64::NEG_INFINITY, f64::max)
    });
    let base_spacing = snap_spacing_mm.unwrap_or(1.0);
    if !base_spacing.is_finite() || base_spacing <= 0.0 {
        return;
    }
    let origin = camera.project(camera.construction_plane_point([0.0, 0.0]));
    let axis_x = camera.project(camera.construction_plane_point([base_spacing, 0.0]));
    let axis_y = camera.project(camera.construction_plane_point([0.0, base_spacing]));
    let pixels_per_base_step = (axis_x
        .position
        .distance(origin.position)
        .min(axis_y.position.distance(origin.position)))
    .max(0.001);
    let mut spacing = base_spacing * (22.0 / pixels_per_base_step).ceil().max(1.0) as f64;
    let visible_lines =
        ((high[0] - low[0]) / spacing).ceil() + ((high[1] - low[1]) / spacing).ceil();
    if visible_lines > 180.0 {
        spacing *= (visible_lines / 180.0).ceil();
    }
    if !spacing.is_finite() || spacing <= 0.0 {
        return;
    }

    for axis in 0..2 {
        let start = (low[axis] / spacing).ceil() * spacing;
        let mut coordinate = start;
        while coordinate <= high[axis] && coordinate.is_finite() {
            let origin_line = coordinate.abs() <= spacing * 1e-9;
            let stroke = if origin_line {
                Stroke::new(1.2, Color32::from_rgb(0, 180, 40))
            } else {
                Stroke::new(1.0, Color32::from_rgb(0, 80, 20))
            };
            let endpoints = if axis == 0 {
                [
                    camera.construction_plane_point([coordinate, low[1]]),
                    camera.construction_plane_point([coordinate, high[1]]),
                ]
            } else {
                [
                    camera.construction_plane_point([low[0], coordinate]),
                    camera.construction_plane_point([high[0], coordinate]),
                ]
            };
            painter.line_segment(
                [
                    camera.project(endpoints[0]).position,
                    camera.project(endpoints[1]).position,
                ],
                stroke,
            );
            let next = coordinate + spacing;
            if next <= coordinate {
                break;
            }
            coordinate = next;
        }
    }
}

fn draw_curve_draft(
    painter: &egui::Painter,
    camera: SceneCamera,
    draft: &CurveDraft,
    hover_position: Option<SnappedPoint>,
) {
    let points = curve_draft_preview_points(draft, hover_position);
    let projected: Vec<_> = points
        .iter()
        .map(|point| camera.project(point.map(|value| value as f32)).position)
        .collect();
    let stroke = Stroke::new(2.2, MATRIX_GREEN);
    for segment in projected.windows(2) {
        painter.line_segment([segment[0], segment[1]], stroke);
    }

    if draft.kind == PrimitiveKind::PolylineCurve && draft.points_mm.len() >= 3 {
        if let (Some(last), Some(first)) = (projected.last().copied(), projected.first().copied()) {
            let closing = Stroke::new(1.5, MATRIX_GREEN_BRIGHT);
            if points.len() > draft.points_mm.len() {
                let target = projected[projected.len() - 1];
                painter.line_segment([target, first], closing);
            } else {
                painter.line_segment([last, first], closing);
            }
        }
    }
    let marker_points = if matches!(
        draft.kind,
        PrimitiveKind::CircleCurve | PrimitiveKind::EllipseCurve | PrimitiveKind::ArcCurve
    ) {
        curve_draft_points_with_hover(draft, hover_position)
    } else {
        points.clone()
    };
    for (index, world_point) in marker_points.iter().enumerate() {
        let point = camera
            .project(world_point.map(|value| value as f32))
            .position;
        let color = if index == 0 {
            MATRIX_GREEN_BRIGHT
        } else {
            MATRIX_GREEN
        };
        painter.circle_filled(point, if index == 0 { 4.0 } else { 3.0 }, color);
    }
}

fn curve_draft_points_with_hover(
    draft: &CurveDraft,
    hover_position: Option<SnappedPoint>,
) -> Vec<[f64; 3]> {
    let mut points = draft.points_mm.clone();
    if let Some(target) = hover_position {
        let target = draft.project_to_plane(target.position_mm);
        let last = *points.last().expect("a curve draft has a first point");
        if target
            .iter()
            .zip(last)
            .map(|(target, last)| (target - last).powi(2))
            .sum::<f64>()
            > 1e-16
        {
            points.push(target);
        }
    }
    points
}

fn curve_draft_preview_points(
    draft: &CurveDraft,
    hover_position: Option<SnappedPoint>,
) -> Vec<[f64; 3]> {
    let points = curve_draft_points_with_hover(draft, hover_position);
    if draft.drawing_mode == CurveDrawingMode::Rectangle && points.len() >= 2 {
        let preview_draft = CurveDraft {
            points_mm: points.clone(),
            ..draft.clone()
        };
        if let Some(corners) = preview_draft.rectangle_profile_points() {
            let origin = points[0];
            let mut rectangle: Vec<_> = corners
                .into_iter()
                .map(|[u, v]| {
                    std::array::from_fn(|axis| {
                        origin[axis] + draft.plane_right[axis] * u + draft.plane_up[axis] * v
                    })
                })
                .collect();
            rectangle.push(rectangle[0]);
            return rectangle;
        }
    }
    match draft.kind {
        PrimitiveKind::CircleCurve if points.len() >= 2 => {
            let center = points[0];
            let relative = std::array::from_fn(|axis| points[1][axis] - center[axis]);
            let radius =
                dot_f64(relative, draft.plane_right).hypot(dot_f64(relative, draft.plane_up));
            if radius > 1e-8 {
                return (0..=64)
                    .map(|index| {
                        let angle = std::f64::consts::TAU * index as f64 / 64.0;
                        std::array::from_fn(|axis| {
                            center[axis]
                                + radius * angle.cos() * draft.plane_right[axis]
                                + radius * angle.sin() * draft.plane_up[axis]
                        })
                    })
                    .collect();
            }
        }
        PrimitiveKind::EllipseCurve if points.len() >= 3 => {
            let preview_draft = CurveDraft {
                points_mm: points.clone(),
                ..draft.clone()
            };
            if let Some((radius_x, radius_y, axis_u, axis_v)) = preview_draft.ellipse_axes() {
                let center = points[0];
                return (0..=64)
                    .map(|index| {
                        let angle = std::f64::consts::TAU * index as f64 / 64.0;
                        let u =
                            radius_x * angle.cos() * axis_u[0] + radius_y * angle.sin() * axis_v[0];
                        let v =
                            radius_x * angle.cos() * axis_u[1] + radius_y * angle.sin() * axis_v[1];
                        std::array::from_fn(|axis| {
                            center[axis] + u * draft.plane_right[axis] + v * draft.plane_up[axis]
                        })
                    })
                    .collect();
            }
        }
        PrimitiveKind::ArcCurve if points.len() >= 3 => {
            let preview_draft = CurveDraft {
                points_mm: points.clone(),
                ..draft.clone()
            };
            if let Some((radius, arc)) = preview_draft.arc_geometry() {
                let center = points[0];
                let start = arc.start_angle_deg.to_radians();
                let sweep = arc.sweep_angle_deg.to_radians();
                let segments = ((arc.sweep_angle_deg / 4.0).ceil() as usize).clamp(2, 90);
                return (0..=segments)
                    .map(|index| {
                        let angle = start + sweep * index as f64 / segments as f64;
                        std::array::from_fn(|axis| {
                            center[axis]
                                + radius * angle.cos() * draft.plane_right[axis]
                                + radius * angle.sin() * draft.plane_up[axis]
                        })
                    })
                    .collect();
            }
        }
        _ => {}
    }
    points
}

// Software Z-buffer renderer for shaded viewport mode
struct ZBufferRenderer {
    width: usize,
    height: usize,
    depth_buffer: Vec<f32>,
    color_buffer: Vec<Color32>,
}

impl ZBufferRenderer {
    fn new(width: usize, height: usize) -> Self {
        let size = width * height;
        Self {
            width,
            height,
            depth_buffer: vec![f32::INFINITY; size],
            color_buffer: vec![Color32::TRANSPARENT; size],
        }
    }

    fn clear(&mut self, color: Color32) {
        self.depth_buffer.fill(f32::INFINITY);
        self.color_buffer.fill(color);
    }

    fn index(&self, x: usize, y: usize) -> usize {
        y * self.width + x
    }

    fn draw_triangle(
        &mut self,
        v0: Pos2,
        v1: Pos2,
        v2: Pos2,
        depth0: f32,
        depth1: f32,
        depth2: f32,
        color: Color32,
    ) {
        // Bounding box
        let min_x = v0.x.min(v1.x).min(v2.x).floor() as i32;
        let max_x = v0.x.max(v1.x).max(v2.x).ceil() as i32;
        let min_y = v0.y.min(v1.y).min(v2.y).floor() as i32;
        let max_y = v0.y.max(v1.y).max(v2.y).ceil() as i32;

        let min_x = min_x.clamp(0, self.width as i32 - 1);
        let max_x = max_x.clamp(0, self.width as i32 - 1);
        let min_y = min_y.clamp(0, self.height as i32 - 1);
        let max_y = max_y.clamp(0, self.height as i32 - 1);

        // Precompute edge functions
        let area = edge_function(v0, v1, v2);
        if area.abs() < 1e-6 {
            return; // Degenerate triangle
        }

        let inv_area = 1.0 / area;

        for y in min_y..=max_y {
            for x in min_x..=max_x {
                let p = Pos2::new(x as f32 + 0.5, y as f32 + 0.5);

                // Barycentric coordinates
                let w0 = edge_function(v1, v2, p) * inv_area;
                let w1 = edge_function(v2, v0, p) * inv_area;
                let w2 = edge_function(v0, v1, p) * inv_area;

                // Check if point is inside triangle (with small epsilon for edge inclusion)
                if w0 >= -1e-4 && w1 >= -1e-4 && w2 >= -1e-4 {
                    // Interpolate depth
                    let depth = w0 * depth0 + w1 * depth1 + w2 * depth2;

                    let idx = self.index(x as usize, y as usize);
                    if depth < self.depth_buffer[idx] {
                        self.depth_buffer[idx] = depth;
                        self.color_buffer[idx] = color;
                    }
                }
            }
        }
    }

    fn to_color_image(&self) -> egui::ColorImage {
        let pixels: Vec<egui::Color32> = self.color_buffer.iter().copied().collect();
        egui::ColorImage::new([self.width, self.height], pixels)
    }
}

fn edge_function(a: Pos2, b: Pos2, c: Pos2) -> f32 {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
}

fn draw_scene_preview_zbuffer(
    painter: &egui::Painter,
    rect: egui::Rect,
    objects: &[SceneItem],
    camera: SceneCamera,
    selected_ids: &BTreeSet<u64>,
    mode: InteractionMode,
    active_kind: PrimitiveKind,
    curve_drawing_mode: CurveDrawingMode,
    hover_position: Option<SnappedPoint>,
    wireframe: bool,
    grid_snap_spacing_mm: Option<f64>,
    copy_preview: &CopyViewportPreview,
    curve_draft: Option<&CurveDraft>,
) {
    // For wireframe mode, fall back to painter's algorithm
    if wireframe {
        draw_scene_preview_painter(
            painter,
            rect,
            objects,
            camera,
            selected_ids,
            mode,
            active_kind,
            curve_drawing_mode,
            hover_position,
            wireframe,
            grid_snap_spacing_mm,
            copy_preview,
            curve_draft,
        );
        return;
    }

    let width = rect.width() as usize;
    let height = rect.height() as usize;
    if width == 0 || height == 0 {
        return;
    }

    let mut renderer = ZBufferRenderer::new(width, height);
    renderer.clear(Color32::from_rgb(0, 20, 0));

    // Draw construction grid first (to background)
    // We'll draw grid on top after Z-buffer

    // Collect all triangles
    struct Triangle {
        v0: Pos2,
        v1: Pos2,
        v2: Pos2,
        depth0: f32,
        depth1: f32,
        depth2: f32,
        color: Color32,
        edge_color: Color32,
    }

    let mut triangles = Vec::new();
    let light = normalize([0.45, -0.6, 0.8]);

    for (item, ghost) in objects
        .iter()
        .map(|item| (item, false))
        .chain(copy_preview.objects.iter().map(|item| (item, true)))
    {
        if !item.is_visible() {
            continue;
        }
        let selected = selected_ids.contains(&item.data.id)
            || copy_preview.selected_ids.contains(&item.data.id);

        if item.mesh.faces.is_empty() {
            // Curves - draw as lines (will handle separately)
            continue;
        }

        for face in &item.mesh.faces {
            if face.indices.len() < 3
                || face
                    .indices
                    .iter()
                    .any(|index| *index >= item.mesh.vertices.len())
            {
                continue;
            }

            // Triangulate face (fan triangulation for convex polygons)
            let indices = &face.indices;
            for i in 1..indices.len() - 1 {
                let i0 = indices[0];
                let i1 = indices[i];
                let i2 = indices[i + 1];

                let v0_3d = item.mesh.vertices[i0];
                let v1_3d = item.mesh.vertices[i1];
                let v2_3d = item.mesh.vertices[i2];

                let p0 = camera.project(v0_3d);
                let p1 = camera.project(v1_3d);
                let p2 = camera.project(v2_3d);

                let brightness = 0.50 + 0.50 * dot(face.normal, light).max(0.0);
                let base = if ghost {
                    [48, 133, 176]
                } else if selected {
                    [62, 168, 151]
                } else {
                    item.layer_color_rgb
                };
                let color = if ghost {
                    Color32::from_rgba_unmultiplied(
                        (base[0] as f32 * brightness).clamp(0.0, 255.0) as u8,
                        (base[1] as f32 * brightness).clamp(0.0, 255.0) as u8,
                        (base[2] as f32 * brightness).clamp(0.0, 255.0) as u8,
                        120,
                    )
                } else {
                    shade(base, brightness)
                };

                let edge_color = if ghost {
                    Color32::from_rgb(100, 255, 150)
                } else if selected {
                    Color32::from_rgb(150, 255, 200)
                } else {
                    Color32::from_rgb(0, 50, 10)
                };

                triangles.push(Triangle {
                    v0: p0.position,
                    v1: p1.position,
                    v2: p2.position,
                    depth0: p0.depth,
                    depth1: p1.depth,
                    depth2: p2.depth,
                    color,
                    edge_color,
                });
            }
        }
    }

    // Sort triangles by average depth (back-to-front for transparency handling)
    // But we use Z-buffer so order doesn't strictly matter for opaque
    triangles.sort_by(|a, b| {
        let da = (a.depth0 + a.depth1 + a.depth2) / 3.0;
        let db = (b.depth0 + b.depth1 + b.depth2) / 3.0;
        da.total_cmp(&db)
    });

    // Rasterize triangles to Z-buffer
    for tri in &triangles {
        renderer.draw_triangle(
            tri.v0, tri.v1, tri.v2,
            tri.depth0, tri.depth1, tri.depth2,
            tri.color,
        );
    }

    // Draw the Z-buffer result as an image
    let color_image = renderer.to_color_image();
    let texture = painter.ctx().load_texture(
        "viewport_zbuffer",
        color_image,
        egui::TextureOptions::LINEAR,
    );
    painter.image(texture.id(), rect, egui::Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);

    // Draw wireframe edges on top
    for tri in &triangles {
        let stroke = Stroke::new(1.0, tri.edge_color);
        painter.line_segment([tri.v0, tri.v1], stroke);
        painter.line_segment([tri.v1, tri.v2], stroke);
        painter.line_segment([tri.v2, tri.v0], stroke);
    }

    // Draw curves (lines)
    for (item, ghost) in objects
        .iter()
        .map(|item| (item, false))
        .chain(copy_preview.objects.iter().map(|item| (item, true)))
    {
        if !item.is_visible() || !item.mesh.faces.is_empty() {
            continue;
        }
        let selected = selected_ids.contains(&item.data.id)
            || copy_preview.selected_ids.contains(&item.data.id);
        let points: Vec<_> = item
            .mesh
            .vertices
            .iter()
            .map(|point| camera.project(*point))
            .collect();
        let kind = item.data.model.kind;
        let closed = !matches!(
            kind,
            PrimitiveKind::LineCurve
                | PrimitiveKind::OpenPolylineCurve
                | PrimitiveKind::BezierCurve
                | PrimitiveKind::ArcCurve
        );
        let segments = if closed {
            points.len()
        } else {
            points.len().saturating_sub(1)
        };
        let stroke = Stroke::new(
            if selected || ghost { 2.8 } else { 2.0 },
            if ghost {
                Color32::from_rgb(60, 220, 100)
            } else if selected {
                ACCENT
            } else {
                Color32::from_rgb(
                    item.layer_color_rgb[0],
                    item.layer_color_rgb[1],
                    item.layer_color_rgb[2],
                )
            },
        );
        for index in 0..segments {
            if points.is_empty() {
                break;
            }
            let next = (index + 1) % points.len();
            painter.line_segment([points[index].position, points[next].position], stroke);
        }
    }

    // Draw construction grid on top
    draw_construction_grid(painter, rect, camera, grid_snap_spacing_mm);

    // Draw curve draft
    if let Some(draft) = curve_draft {
        draw_curve_draft(painter, camera, draft, hover_position);
    }

    // Draw empty canvas text
    if objects.is_empty() && copy_preview.objects.is_empty() && curve_draft.is_none() {
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "Blank canvas\nChoose a tool, then click the viewport to place it",
            egui::FontId::proportional(18.0),
            MATRIX_TEXT_DIM,
        );
    }

    // Draw copy preview
    if let (Some(base), Some(target)) = (copy_preview.base_point_mm, copy_preview.target_point_mm) {
        let base = camera.project(base.map(|value| value as f32)).position;
        let target = camera.project(target.map(|value| value as f32)).position;
        let difference = target - base;
        let dash_count = (difference.length() / 10.0).ceil().clamp(1.0, 64.0) as usize;
        for index in (0..dash_count).step_by(2) {
            let start = difference * (index as f32 / dash_count as f32);
            let end = difference * ((index + 1).min(dash_count) as f32 / dash_count as f32);
            painter.line_segment(
                [base + start, base + end],
                Stroke::new(1.4, Color32::from_rgb(60, 220, 100)),
            );
        }
        painter.circle_filled(base, 3.5, MATRIX_GREEN_BRIGHT);
        painter.circle_stroke(
            target,
            5.0,
            Stroke::new(1.5, Color32::from_rgb(60, 220, 100)),
        );
    }

    // Draw hover snap indicator
    if let Some(snapped) = hover_position {
        let point = camera
            .project(snapped.position_mm.map(|value| value as f32))
            .position;
        let snap_color = match snapped.kind {
            SnapKind::None | SnapKind::Grid => ACCENT,
            SnapKind::CurveVertex => Color32::from_rgb(255, 200, 80),
            SnapKind::CurveMidpoint => Color32::from_rgb(100, 255, 180),
            SnapKind::CurveCenter => Color32::from_rgb(180, 150, 255),
            SnapKind::CurveEdge => Color32::from_rgb(100, 255, 100),
        };
        painter.line_segment(
            [point + Vec2::new(-7.0, 0.0), point + Vec2::new(7.0, 0.0)],
            Stroke::new(1.4, snap_color),
        );
        painter.line_segment(
            [point + Vec2::new(0.0, -7.0), point + Vec2::new(0.0, 7.0)],
            Stroke::new(1.4, snap_color),
        );
        match snapped.kind {
            SnapKind::CurveVertex => {
                painter.circle_stroke(point, 5.0, Stroke::new(1.4, snap_color));
            }
            SnapKind::CurveMidpoint => {
                painter.rect_stroke(
                    egui::Rect::from_center_size(point, Vec2::splat(8.0)),
                    egui::CornerRadius::ZERO,
                    Stroke::new(1.4, snap_color),
                    egui::StrokeKind::Inside,
                );
            }
            SnapKind::CurveCenter => {
                let diamond = [
                    point + Vec2::new(0.0, -6.0),
                    point + Vec2::new(6.0, 0.0),
                    point + Vec2::new(0.0, 6.0),
                    point + Vec2::new(-6.0, 0.0),
                    point + Vec2::new(0.0, -6.0),
                ];
                painter.add(egui::Shape::line(diamond.to_vec(), Stroke::new(1.4, snap_color)));
            }
            SnapKind::CurveEdge => {
                painter.rect_stroke(
                    egui::Rect::from_center_size(point, Vec2::splat(10.0)),
                    egui::CornerRadius::ZERO,
                    Stroke::new(1.4, snap_color),
                    egui::StrokeKind::Inside,
                );
            }
            SnapKind::None | SnapKind::Grid => {}
        }
        let snap_label = match snapped.kind {
            SnapKind::None => "",
            SnapKind::Grid => " · Grid",
            SnapKind::CurveVertex => " · Endpoint",
            SnapKind::CurveMidpoint => " · Midpoint",
            SnapKind::CurveCenter => " · Center",
            SnapKind::CurveEdge => " · Edge",
        };
        painter.text(
            point + Vec2::new(10.0, -10.0),
            egui::Align2::LEFT_BOTTOM,
            format!(
                "{} · {:.2}, {:.2} mm{snap_label}",
                if mode == InteractionMode::Copy {
                    if copy_preview.base_point_mm.is_some() {
                        "Copy target"
                    } else {
                        "Copy base"
                    }
                } else if let Some(draft) = curve_draft {
                    match draft.kind {
                        PrimitiveKind::LineCurve => {
                            if draft.points_mm.len() == 1 {
                                "Line endpoint"
                            } else {
                                "Line"
                            }
                        }
                        PrimitiveKind::OpenPolylineCurve => "Polyline point",
                        PrimitiveKind::PolylineCurve
                            if draft.drawing_mode == CurveDrawingMode::Rectangle =>
                        {
                            "Rectangle opposite corner"
                        }
                        PrimitiveKind::PolylineCurve => "Profile point",
                        PrimitiveKind::CircleCurve => "Circle radius",
                        PrimitiveKind::EllipseCurve if draft.points_mm.len() == 1 => {
                            "Ellipse major axis"
                        }
                        PrimitiveKind::EllipseCurve => "Ellipse minor axis",
                        PrimitiveKind::ArcCurve if draft.points_mm.len() == 1 => "Arc start",
                        PrimitiveKind::ArcCurve => "Arc endpoint",
                        _ => active_kind.display_name(),
                    }
                } else {
                    active_kind.display_name()
                },
                snapped.position_mm[0],
                snapped.position_mm[1]
            ),
            egui::FontId::proportional(12.0),
            snap_color,
        );
    }
}

// Main dispatch function - uses Z-buffer for shaded, painter for wireframe
fn draw_scene_preview(
    painter: &egui::Painter,
    rect: egui::Rect,
    objects: &[SceneItem],
    camera: SceneCamera,
    selected_ids: &BTreeSet<u64>,
    mode: InteractionMode,
    active_kind: PrimitiveKind,
    curve_drawing_mode: CurveDrawingMode,
    hover_position: Option<SnappedPoint>,
    wireframe: bool,
    grid_snap_spacing_mm: Option<f64>,
    copy_preview: &CopyViewportPreview,
    curve_draft: Option<&CurveDraft>,
) {
    if wireframe {
        draw_scene_preview_painter(
            painter,
            rect,
            objects,
            camera,
            selected_ids,
            mode,
            active_kind,
            curve_drawing_mode,
            hover_position,
            wireframe,
            grid_snap_spacing_mm,
            copy_preview,
            curve_draft,
        );
    } else {
        draw_scene_preview_zbuffer(
            painter,
            rect,
            objects,
            camera,
            selected_ids,
            mode,
            active_kind,
            curve_drawing_mode,
            hover_position,
            wireframe,
            grid_snap_spacing_mm,
            copy_preview,
            curve_draft,
        );
    }
}

fn draw_scene_preview_painter(
    painter: &egui::Painter,
    rect: egui::Rect,
    objects: &[SceneItem],
    camera: SceneCamera,
    selected_ids: &BTreeSet<u64>,
    mode: InteractionMode,
    active_kind: PrimitiveKind,
    curve_drawing_mode: CurveDrawingMode,
    hover_position: Option<SnappedPoint>,
    wireframe: bool,
    grid_snap_spacing_mm: Option<f64>,
    copy_preview: &CopyViewportPreview,
    curve_draft: Option<&CurveDraft>,
) {
    painter.rect_filled(
        rect,
        egui::CornerRadius::ZERO,
        Color32::from_rgb(0, 20, 0),
    );
    draw_construction_grid(painter, rect, camera, grid_snap_spacing_mm);

    let mut faces = Vec::new();
    for (item, ghost) in objects
        .iter()
        .map(|item| (item, false))
        .chain(copy_preview.objects.iter().map(|item| (item, true)))
    {
        if !item.is_visible() {
            continue;
        }
        let selected = selected_ids.contains(&item.data.id)
            || copy_preview.selected_ids.contains(&item.data.id);
        if item.mesh.faces.is_empty() {
            let points: Vec<_> = item
                .mesh
                .vertices
                .iter()
                .map(|point| camera.project(*point))
                .collect();
            let kind = item.data.model.kind;
            let closed = !matches!(
                kind,
                PrimitiveKind::LineCurve
                    | PrimitiveKind::OpenPolylineCurve
                    | PrimitiveKind::BezierCurve
                    | PrimitiveKind::ArcCurve
            );
            let segments = if closed {
                points.len()
            } else {
                points.len().saturating_sub(1)
            };
            let stroke = Stroke::new(
                if selected || ghost { 2.8 } else { 2.0 },
                if ghost {
                    Color32::from_rgb(60, 220, 100)
                } else if selected {
                    ACCENT
                } else {
                    Color32::from_rgb(
                        item.layer_color_rgb[0],
                        item.layer_color_rgb[1],
                        item.layer_color_rgb[2],
                    )
                },
            );
            for index in 0..segments {
                if points.is_empty() {
                    break;
                }
                let next = (index + 1) % points.len();
                painter.line_segment([points[index].position, points[next].position], stroke);
            }
            continue;
        }

        for face in &item.mesh.faces {
            if face.indices.len() < 3
                || face
                    .indices
                    .iter()
                    .any(|index| *index >= item.mesh.vertices.len())
            {
                continue;
            }
            let projected: Vec<_> = face
                .indices
                .iter()
                .map(|index| camera.project(item.mesh.vertices[*index]))
                .collect();
            let depth =
                projected.iter().map(|point| point.depth).sum::<f32>() / projected.len() as f32;
            faces.push((
                depth,
                projected
                    .into_iter()
                    .map(|point| point.position)
                    .collect::<Vec<_>>(),
                face.normal,
                selected,
                ghost,
                item.layer_color_rgb,
            ));
        }
    }
    faces.sort_by(|left, right| left.0.total_cmp(&right.0));
    let light = normalize([0.45, -0.6, 0.8]);
    for (_, points, normal, selected, ghost, layer_color) in faces {
        if wireframe {
            let stroke = Stroke::new(
                if selected || ghost { 2.1 } else { 1.1 },
                if ghost {
                    Color32::from_rgb(60, 220, 100)
                } else if selected {
                    ACCENT
                } else {
                    Color32::from_rgb(layer_color[0], layer_color[1], layer_color[2])
                },
            );
            for index in 0..points.len() {
                painter.line_segment([points[index], points[(index + 1) % points.len()]], stroke);
            }
        } else {
            let brightness = 0.50 + 0.50 * dot(normal, light).max(0.0);
            let base = if ghost {
                [48, 133, 176]
            } else if selected {
                [62, 168, 151]
            } else {
                layer_color
            };
            painter.add(Shape::convex_polygon(
                points,
                if ghost {
                    Color32::from_rgba_unmultiplied(
                        (base[0] as f32 * brightness).clamp(0.0, 255.0) as u8,
                        (base[1] as f32 * brightness).clamp(0.0, 255.0) as u8,
                        (base[2] as f32 * brightness).clamp(0.0, 255.0) as u8,
                        120,
                    )
                } else {
                    shade(base, brightness)
                },
                Stroke::new(
                    if selected || ghost { 1.8 } else { 1.0 },
                    if ghost {
                        Color32::from_rgb(100, 255, 150)
                    } else if selected {
                        Color32::from_rgb(150, 255, 200)
                    } else {
                        Color32::from_rgb(0, 50, 10)
                    },
                ),
            ));
        }
    }

    if let Some(draft) = curve_draft {
        draw_curve_draft(painter, camera, draft, hover_position);
    }

    if objects.is_empty() && copy_preview.objects.is_empty() && curve_draft.is_none() {
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "Blank canvas\nChoose a tool, then click the viewport to place it",
            egui::FontId::proportional(18.0),
            MATRIX_TEXT_DIM,
        );
    }
    if let (Some(base), Some(target)) = (copy_preview.base_point_mm, copy_preview.target_point_mm) {
        let base = camera.project(base.map(|value| value as f32)).position;
        let target = camera.project(target.map(|value| value as f32)).position;
        let difference = target - base;
        let dash_count = (difference.length() / 10.0).ceil().clamp(1.0, 64.0) as usize;
        for index in (0..dash_count).step_by(2) {
            let start = difference * (index as f32 / dash_count as f32);
            let end = difference * ((index + 1).min(dash_count) as f32 / dash_count as f32);
            painter.line_segment(
                [base + start, base + end],
                Stroke::new(1.4, Color32::from_rgb(60, 220, 100)),
            );
        }
        painter.circle_filled(base, 3.5, MATRIX_GREEN_BRIGHT);
        painter.circle_stroke(
            target,
            5.0,
            Stroke::new(1.5, Color32::from_rgb(60, 220, 100)),
        );
    }
    if let Some(snapped) = hover_position {
        let point = camera
            .project(snapped.position_mm.map(|value| value as f32))
            .position;
        let snap_color = match snapped.kind {
            SnapKind::None | SnapKind::Grid => ACCENT,
            SnapKind::CurveVertex => Color32::from_rgb(255, 200, 80),
            SnapKind::CurveMidpoint => Color32::from_rgb(100, 255, 180),
            SnapKind::CurveCenter => Color32::from_rgb(180, 150, 255),
            SnapKind::CurveEdge => Color32::from_rgb(100, 255, 100),
        };
        painter.line_segment(
            [point + Vec2::new(-7.0, 0.0), point + Vec2::new(7.0, 0.0)],
            Stroke::new(1.4, snap_color),
        );
        painter.line_segment(
            [point + Vec2::new(0.0, -7.0), point + Vec2::new(0.0, 7.0)],
            Stroke::new(1.4, snap_color),
        );
        match snapped.kind {
            SnapKind::CurveVertex => {
                painter.circle_stroke(point, 5.0, Stroke::new(1.4, snap_color));
            }
            SnapKind::CurveMidpoint => {
                painter.rect_stroke(
                    egui::Rect::from_center_size(point, Vec2::splat(8.0)),
                    egui::CornerRadius::ZERO,
                    Stroke::new(1.4, snap_color),
                    egui::StrokeKind::Inside,
                );
            }
            SnapKind::CurveCenter => {
                let diamond = [
                    point + Vec2::new(0.0, -6.0),
                    point + Vec2::new(6.0, 0.0),
                    point + Vec2::new(0.0, 6.0),
                    point + Vec2::new(-6.0, 0.0),
                    point + Vec2::new(0.0, -6.0),
                ];
                painter.add(egui::Shape::line(diamond.to_vec(), Stroke::new(1.4, snap_color)));
            }
            SnapKind::CurveEdge => {
                painter.rect_stroke(
                    egui::Rect::from_center_size(point, Vec2::splat(10.0)),
                    egui::CornerRadius::ZERO,
                    Stroke::new(1.4, snap_color),
                    egui::StrokeKind::Inside,
                );
            }
            SnapKind::None | SnapKind::Grid => {}
        }
        let snap_label = match snapped.kind {
            SnapKind::None => "",
            SnapKind::Grid => " · Grid",
            SnapKind::CurveVertex => " · Endpoint",
            SnapKind::CurveMidpoint => " · Midpoint",
            SnapKind::CurveCenter => " · Center",
            SnapKind::CurveEdge => " · Edge",
        };
        painter.text(
            point + Vec2::new(10.0, -10.0),
            egui::Align2::LEFT_BOTTOM,
            format!(
                "{} · {:.2}, {:.2} mm{snap_label}",
                if mode == InteractionMode::Copy {
                    if copy_preview.base_point_mm.is_some() {
                        "Copy target"
                    } else {
                        "Copy base"
                    }
                } else if let Some(draft) = curve_draft {
                    match draft.kind {
                        PrimitiveKind::LineCurve => {
                            if draft.points_mm.len() == 1 {
                                "Line endpoint"
                            } else {
                                "Line"
                            }
                        }
                        PrimitiveKind::OpenPolylineCurve => "Polyline point",
                        PrimitiveKind::PolylineCurve
                            if draft.drawing_mode == CurveDrawingMode::Rectangle =>
                        {
                            "Rectangle opposite corner"
                        }
                        PrimitiveKind::PolylineCurve => "Profile point",
                        PrimitiveKind::CircleCurve => "Circle radius",
                        PrimitiveKind::EllipseCurve if draft.points_mm.len() == 1 => {
                            "Ellipse major axis"
                        }
                        PrimitiveKind::EllipseCurve => "Ellipse minor axis",
                        PrimitiveKind::ArcCurve if draft.points_mm.len() == 1 => "Arc start",
                        PrimitiveKind::ArcCurve => "Arc endpoint",
                        _ => active_kind.display_name(),
                    }
                } else {
                    active_kind.display_name()
                },
                snapped.position_mm[0],
                snapped.position_mm[1]
            ),
            egui::FontId::proportional(12.0),
            snap_color,
        );
    }
    let instruction = match mode {
        InteractionMode::Place
            if curve_draft.is_none() && active_kind == PrimitiveKind::LineCurve =>
        {
            "Line · click start, then endpoint · Ctrl+Z removes a point".to_owned()
        }
        InteractionMode::Place
            if curve_draft.is_none() && active_kind == PrimitiveKind::OpenPolylineCurve =>
        {
            "Open polyline · click vertices · Enter or Finish curve to complete".to_owned()
        }
        InteractionMode::Place
            if curve_draft.is_none()
                && active_kind == PrimitiveKind::PolylineCurve
                && curve_drawing_mode == CurveDrawingMode::Points =>
        {
            "Closed polyline · click 3+ profile points · Enter or Finish curve to complete"
                .to_owned()
        }
        InteractionMode::Place
            if curve_draft.is_none() && active_kind == PrimitiveKind::CircleCurve =>
        {
            "Circle · click center and circumference · F3/F9 snapping applies".to_owned()
        }
        InteractionMode::Place
            if curve_draft.is_none() && active_kind == PrimitiveKind::EllipseCurve =>
        {
            "Ellipse · click center, major end, and minor-axis distance".to_owned()
        }
        InteractionMode::Place
            if curve_draft.is_none() && active_kind == PrimitiveKind::ArcCurve =>
        {
            "Arc · click center, start, and counter-clockwise endpoint".to_owned()
        }
        InteractionMode::Place
            if active_kind == PrimitiveKind::PolylineCurve
                && curve_drawing_mode == CurveDrawingMode::Rectangle =>
        {
            "Rectangle · click two opposite corners · F3/F9 snapping applies".to_owned()
        }
        InteractionMode::Place => match curve_draft.map(|draft| draft.kind) {
            Some(PrimitiveKind::LineCurve) => {
                "Line · click start, then endpoint · Ctrl+Z removes a point".to_owned()
            }
            Some(PrimitiveKind::OpenPolylineCurve) => {
                "Open polyline · click vertices · Enter or Finish curve to complete".to_owned()
            }
            Some(PrimitiveKind::PolylineCurve) => {
                "Closed polyline · click 3+ profile points · Enter or Finish curve to complete"
                    .to_owned()
            }
            Some(PrimitiveKind::CircleCurve) => {
                "Circle · click center and circumference · F3/F9 snapping applies".to_owned()
            }
            Some(PrimitiveKind::EllipseCurve) => {
                "Ellipse · click center, major end, and minor-axis distance".to_owned()
            }
            Some(PrimitiveKind::ArcCurve) => {
                "Arc · click center, start, and counter-clockwise endpoint · Ctrl+Z removes a point"
                    .to_owned()
            }
            _ => format!(
                "Place {} · click to add · Esc to select · right-drag to orbit",
                active_kind.display_name()
            ),
        },
        InteractionMode::Copy => {
            "Copy · click base, then target · click again to repeat · Esc to finish".to_owned()
        }
        InteractionMode::Select => {
            "Select · drag empty space to box-select · Shift/Ctrl adds · right-drag orbits"
                .to_owned()
        }
    };
    painter.text(
        Pos2::new(rect.left() + 12.0, rect.bottom() - 12.0),
        egui::Align2::LEFT_BOTTOM,
        instruction,
        egui::FontId::proportional(12.0),
        MATRIX_TEXT_DIM,
    );
    painter.rect_stroke(
        rect,
        egui::CornerRadius::ZERO,
        Stroke::new(1.0, MATRIX_EDGE),
        egui::StrokeKind::Inside,
    );
}

fn pick_scene_object(objects: &[SceneItem], pointer: Pos2, camera: SceneCamera) -> Option<u64> {
    let mut selected = None;
    let mut closest_depth = f32::NEG_INFINITY;
    for item in objects.iter().rev() {
        if !item.is_selectable() {
            continue;
        }
        if item.mesh.faces.is_empty() {
            let points: Vec<_> = item
                .mesh
                .vertices
                .iter()
                .map(|point| camera.project(*point))
                .collect();
            let kind = item.data.model.kind;
            let closed = !matches!(
                kind,
                PrimitiveKind::LineCurve
                    | PrimitiveKind::OpenPolylineCurve
                    | PrimitiveKind::BezierCurve
                    | PrimitiveKind::ArcCurve
            );
            let segments = if closed {
                points.len()
            } else {
                points.len().saturating_sub(1)
            };
            for index in 0..segments {
                if points.is_empty() {
                    break;
                }
                let next = (index + 1) % points.len();
                if distance_to_segment(pointer, points[index].position, points[next].position)
                    <= 8.0
                {
                    let depth = (points[index].depth + points[next].depth) * 0.5;
                    if depth > closest_depth {
                        selected = Some(item.data.id);
                        closest_depth = depth;
                    }
                }
            }
            continue;
        }
        for face in &item.mesh.faces {
            if face.indices.len() < 3
                || face
                    .indices
                    .iter()
                    .any(|index| *index >= item.mesh.vertices.len())
            {
                continue;
            }
            let polygon: Vec<_> = face
                .indices
                .iter()
                .map(|index| camera.project(item.mesh.vertices[*index]))
                .collect();
            for index in 1..polygon.len() - 1 {
                if let Some(depth) =
                    point_in_triangle_depth(pointer, polygon[0], polygon[index], polygon[index + 1])
                {
                    if depth > closest_depth {
                        selected = Some(item.data.id);
                        closest_depth = depth;
                    }
                }
            }
        }
    }
    selected
}

fn point_in_triangle_depth(
    point: Pos2,
    a: ProjectedPoint,
    b: ProjectedPoint,
    c: ProjectedPoint,
) -> Option<f32> {
    let cross = |u: Vec2, v: Vec2| u.x * v.y - u.y * v.x;
    let av = a.position - point;
    let bv = b.position - point;
    let cv = c.position - point;
    let area = cross(b.position - a.position, c.position - a.position);
    if area.abs() <= f32::EPSILON {
        return None;
    }
    let wa = cross(bv, cv) / area;
    let wb = cross(cv, av) / area;
    let wc = cross(av, bv) / area;
    if wa >= -1e-4 && wb >= -1e-4 && wc >= -1e-4 {
        Some(wa * a.depth + wb * b.depth + wc * c.depth)
    } else {
        None
    }
}

fn distance_to_segment(point: Pos2, a: Pos2, b: Pos2) -> f32 {
    let segment = b - a;
    let length_squared = segment.length_sq();
    if length_squared <= f32::EPSILON {
        return point.distance(a);
    }
    let fraction = ((point - a).dot(segment) / length_squared).clamp(0.0, 1.0);
    point.distance(a + segment * fraction)
}

fn make_model_preview_mesh_mm(model: PrimitiveModel) -> PreviewMesh {
    let parameters = model.values();
    let extent = preview_model_extent(
        model.kind,
        parameters,
        model.profile,
        model.line.unwrap_or_default(),
        model.open_polyline.unwrap_or_default(),
        model.extrusion_direction,
    );
    let mut mesh = make_preview_mesh(
        model.kind,
        parameters,
        model.profile,
        model.arc.unwrap_or_default(),
        model.line.unwrap_or_default(),
        model.open_polyline.unwrap_or_default(),
        model.extrusion_direction,
        model.revolution_angle_deg,
    );
    transform_preview_mesh(
        &mut mesh,
        model.kind,
        parameters,
        model.profile,
        model.line.unwrap_or_default(),
        model.open_polyline.unwrap_or_default(),
        model.extrusion_direction,
        model.transform,
    );
    if let Some(pattern) = model.pattern {
        mesh = array_preview_mesh(&mesh, pattern, extent);
    }
    for point in &mut mesh.vertices {
        for coordinate in point {
            *coordinate *= extent as f32;
        }
    }
    mesh
}

fn placement_preview_item(
    model: PrimitiveModel,
    position_mm: [f64; 3],
) -> Result<SceneItem, Box<dyn Error>> {
    let mut transform = model.transform;
    for (axis, value) in position_mm.into_iter().enumerate() {
        transform.translation_mm[axis] += value;
    }
    let model = model.with_transform(transform)?;
    let data = SceneObjectData::new(u64::MAX, model);
    Ok(SceneItem {
        data,
        mesh: make_model_preview_mesh_mm(model),
        analysis: None,
        layer_visible: true,
        layer_locked: false,
        layer_color_rgb: SceneLayerData::default_layer().color_rgb,
    })
}

fn scene_item_from_model(data: SceneObjectData) -> SceneItem {
    build_scene_item(data, 0.05, 0.35).unwrap_or_else(|_| SceneItem {
        data,
        mesh: make_model_preview_mesh_mm(data.model),
        analysis: None,
        layer_visible: true,
        layer_locked: false,
        layer_color_rgb: SceneLayerData::default_layer().color_rgb,
    })
}

fn models_are_similar(left: PrimitiveModel, right: PrimitiveModel) -> bool {
    let mut left = left;
    let mut right = right;
    left.transform = TransformParams::IDENTITY;
    right.transform = TransformParams::IDENTITY;
    left == right
}

fn build_scene_item(
    data: SceneObjectData,
    linear_deflection_mm: f64,
    angular_deflection_rad: f64,
) -> Result<SceneItem, Box<dyn Error>> {
    let model = data.model;
    let kernel = openjewelcad_cad_ffi::Kernel::from_environment()?;
    let shape = model.create_shape(&kernel)?;
    let valid = shape.is_valid()?;
    let bounds_mm = shape.bounds_mm()?;
    let (length_mm, volume_mm3, surface_area_mm2, center_of_mass_mm) = if model.kind.is_curve() {
        (shape.length_mm()?, 0.0, 0.0, [0.0; 3])
    } else {
        let properties = shape.mass_properties()?;
        (
            0.0,
            if model.kind.is_surface() {
                0.0
            } else {
                properties[0]
            },
            properties[1],
            [properties[2], properties[3], properties[4]],
        )
    };
    let analysis = ShapeAnalysis {
        length_mm,
        volume_mm3,
        surface_area_mm2,
        center_of_mass_mm,
        valid,
        bounds_mm,
    };
    let mesh = if model.kind.is_curve() {
        make_model_preview_mesh_mm(model)
    } else {
        PreviewMesh::from_occt(shape.tessellate(linear_deflection_mm, angular_deflection_rad)?)?
    };
    Ok(SceneItem {
        data,
        mesh,
        analysis: Some(analysis),
        layer_visible: true,
        layer_locked: false,
        layer_color_rgb: SceneLayerData::default_layer().color_rgb,
    })
}

fn array_preview_mesh(base: &PreviewMesh, pattern: PatternFeature, extent: f64) -> PreviewMesh {
    let vertices_per_copy = base.vertices.len();
    let mut vertices = Vec::with_capacity(vertices_per_copy * pattern.copies as usize);
    let mut faces = Vec::with_capacity(base.faces.len() * pattern.copies as usize);
    for copy in 0..pattern.copies {
        let offset = vertices.len();
        let angle = (f64::from(copy) * pattern.angle_step_deg).to_radians();
        let (sin_angle, cos_angle) = angle.sin_cos();
        for point in &base.vertices {
            let mut point = point.map(f64::from);
            match pattern.mode {
                PatternMode::Linear => {
                    for axis in 0..3 {
                        point[axis] +=
                            pattern.step_mm[axis] * f64::from(copy) / extent.max(f64::EPSILON);
                    }
                }
                PatternMode::PolarZ => {
                    let x = point[0] * cos_angle - point[1] * sin_angle;
                    let y = point[0] * sin_angle + point[1] * cos_angle;
                    point[0] = x;
                    point[1] = y;
                }
            }
            vertices.push(point.map(|coordinate| coordinate as f32));
        }
        for face in &base.faces {
            let mut normal = face.normal;
            if pattern.mode == PatternMode::PolarZ {
                let x = f64::from(normal[0]) * cos_angle - f64::from(normal[1]) * sin_angle;
                let y = f64::from(normal[0]) * sin_angle + f64::from(normal[1]) * cos_angle;
                normal[0] = x as f32;
                normal[1] = y as f32;
            }
            faces.push(PreviewFace {
                indices: face.indices.iter().map(|index| index + offset).collect(),
                normal,
            });
        }
    }
    PreviewMesh { vertices, faces }
}

fn make_preview_mesh(
    kind: PrimitiveKind,
    parameters: [f64; 3],
    profile: PolygonProfile,
    arc: ArcFeature,
    line: LineFeature,
    open_polyline: OpenPolylineFeature,
    extrusion_direction: [f64; 3],
    revolution_angle_deg: f64,
) -> PreviewMesh {
    match kind {
        PrimitiveKind::Box => box_preview_mesh(parameters),
        PrimitiveKind::Cylinder => cylinder_preview_mesh(parameters[0], parameters[1]),
        PrimitiveKind::Cone => cone_preview_mesh(parameters[0], parameters[1]),
        PrimitiveKind::TruncatedCone => {
            truncated_cone_preview_mesh(parameters[0], parameters[1], parameters[2])
        }
        PrimitiveKind::Ellipsoid => {
            ellipsoid_preview_mesh(parameters[0], parameters[1], parameters[2])
        }
        PrimitiveKind::Pipe => pipe_preview_mesh(parameters[0], parameters[1], parameters[2]),
        PrimitiveKind::Sphere => sphere_preview_mesh(parameters[0]),
        PrimitiveKind::Torus => torus_preview_mesh(parameters[0], parameters[1]),
        PrimitiveKind::RingBand => pipe_preview_mesh(
            parameters[0] * 0.5 + parameters[1],
            parameters[0] * 0.5,
            parameters[2],
        ),
        PrimitiveKind::RoundBrilliant => round_brilliant_preview_mesh(parameters),
        PrimitiveKind::LineCurve => {
            let extent = preview_extent(kind, parameters, profile, line, open_polyline);
            PreviewMesh {
                vertices: vec![
                    scaled_point([line.start_mm[0], line.start_mm[1], 0.0], extent),
                    scaled_point([line.end_mm[0], line.end_mm[1], 0.0], extent),
                ],
                faces: Vec::new(),
            }
        }
        PrimitiveKind::LineSurface => open_curve_surface_preview_mesh(
            &[line.start_mm, line.end_mm],
            parameters[0],
            extrusion_direction,
            preview_extent(kind, parameters, profile, line, open_polyline),
        ),
        PrimitiveKind::OpenPolylineCurve => {
            let extent = preview_extent(kind, parameters, profile, line, open_polyline);
            PreviewMesh {
                vertices: open_polyline
                    .points()
                    .iter()
                    .map(|point| scaled_point([point[0], point[1], 0.0], extent))
                    .collect(),
                faces: Vec::new(),
            }
        }
        PrimitiveKind::BezierCurve => {
            let extent = preview_extent(kind, parameters, profile, line, open_polyline);
            let points = sampled_bezier_points(open_polyline.points(), 48);
            PreviewMesh {
                vertices: points
                    .iter()
                    .map(|point| scaled_point([point[0], point[1], 0.0], extent))
                    .collect(),
                faces: Vec::new(),
            }
        }
        PrimitiveKind::OpenPolylineSurface => open_curve_surface_preview_mesh(
            open_polyline.points(),
            parameters[0],
            extrusion_direction,
            preview_extent(kind, parameters, profile, line, open_polyline),
        ),
        PrimitiveKind::BezierSurface => {
            let extent = preview_model_extent(
                kind,
                parameters,
                profile,
                line,
                open_polyline,
                extrusion_direction,
            );
            let points = sampled_bezier_points(open_polyline.points(), 48);
            open_curve_surface_preview_mesh(&points, parameters[0], extrusion_direction, extent)
        }
        PrimitiveKind::RevolvedSurface => revolved_open_polyline_surface_preview_mesh(
            open_polyline.points(),
            preview_extent(kind, parameters, profile, line, open_polyline),
            revolution_angle_deg,
        ),
        PrimitiveKind::RevolvedBezierSurface => {
            let points = sampled_bezier_points(open_polyline.points(), 48);
            revolved_open_polyline_surface_preview_mesh(
                &points,
                preview_extent(kind, parameters, profile, line, open_polyline),
                revolution_angle_deg,
            )
        }
        PrimitiveKind::PolylineCurve => polyline_curve_preview_mesh(profile),
        PrimitiveKind::ArcCurve => arc_curve_preview_mesh(
            parameters[0],
            arc,
            preview_extent(kind, parameters, profile, line, open_polyline),
        ),
        PrimitiveKind::ArcSurface => {
            let extent = preview_extent(kind, parameters, profile, line, open_polyline);
            let points = sampled_arc_points(parameters[0], arc);
            open_curve_surface_preview_mesh(&points, parameters[1], extrusion_direction, extent)
        }
        PrimitiveKind::CircleCurve => polyline_curve_preview_mesh(circle_profile(parameters[0])),
        PrimitiveKind::EllipseCurve => {
            polyline_curve_preview_mesh(ellipse_profile(parameters[0], parameters[1]))
        }
        PrimitiveKind::PlanarSurface => planar_surface_preview_mesh(profile),
        PrimitiveKind::PlanarCircleSurface => {
            planar_surface_preview_mesh(circle_profile(parameters[0]))
        }
        PrimitiveKind::PlanarEllipseSurface => {
            planar_surface_preview_mesh(ellipse_profile(parameters[0], parameters[1]))
        }
        PrimitiveKind::ExtrudedPolygon => {
            polygon_prism_preview_mesh(profile, parameters[0], extrusion_direction)
        }
        PrimitiveKind::ExtrudedCircle => polygon_prism_preview_mesh(
            circle_profile(parameters[0]),
            parameters[1],
            extrusion_direction,
        ),
        PrimitiveKind::ExtrudedEllipse => polygon_prism_preview_mesh(
            ellipse_profile(parameters[0], parameters[1]),
            parameters[2],
            extrusion_direction,
        ),
        PrimitiveKind::RevolvedSolid => revolved_profile_preview_mesh(profile),
    }
}

fn sampled_bezier_points(control_points: &[[f64; 2]], segments: usize) -> Vec<[f64; 2]> {
    if control_points.len() != 4 || segments == 0 {
        return Vec::new();
    }
    (0..=segments)
        .map(|step| {
            let t = step as f64 / segments as f64;
            let one_minus_t = 1.0 - t;
            let weights = [
                one_minus_t.powi(3),
                3.0 * one_minus_t.powi(2) * t,
                3.0 * one_minus_t * t.powi(2),
                t.powi(3),
            ];
            let mut point = [0.0; 2];
            for (control, weight) in control_points.iter().zip(weights) {
                point[0] += control[0] * weight;
                point[1] += control[1] * weight;
            }
            point
        })
        .collect()
}

fn open_curve_surface_preview_mesh(
    points: &[[f64; 2]],
    height_mm: f64,
    direction: [f64; 3],
    extent: f64,
) -> PreviewMesh {
    let length = direction[0].hypot(direction[1]).hypot(direction[2]);
    if !length.is_finite() || length <= 1e-12 || !height_mm.is_finite() {
        return PreviewMesh {
            vertices: Vec::new(),
            faces: Vec::new(),
        };
    }
    let offset = direction.map(|component| component / length * height_mm);
    let mut vertices = Vec::with_capacity(points.len().saturating_sub(1) * 4);
    let mut faces = Vec::with_capacity(points.len().saturating_sub(1));
    for segment in points.windows(2) {
        let base = vertices.len();
        vertices.extend([
            scaled_point([segment[0][0], segment[0][1], 0.0], extent),
            scaled_point([segment[1][0], segment[1][1], 0.0], extent),
            scaled_point(
                [
                    segment[1][0] + offset[0],
                    segment[1][1] + offset[1],
                    offset[2],
                ],
                extent,
            ),
            scaled_point(
                [
                    segment[0][0] + offset[0],
                    segment[0][1] + offset[1],
                    offset[2],
                ],
                extent,
            ),
        ]);
        let first = vertices[base];
        let second = vertices[base + 1];
        let third = vertices[base + 2];
        let ab = [
            second[0] - first[0],
            second[1] - first[1],
            second[2] - first[2],
        ];
        let ac = [
            third[0] - first[0],
            third[1] - first[1],
            third[2] - first[2],
        ];
        let normal = normalize([
            ab[1] * ac[2] - ab[2] * ac[1],
            ab[2] * ac[0] - ab[0] * ac[2],
            ab[0] * ac[1] - ab[1] * ac[0],
        ]);
        faces.push(PreviewFace {
            indices: vec![base, base + 1, base + 2, base + 3],
            normal,
        });
    }
    PreviewMesh { vertices, faces }
}

fn revolved_open_polyline_surface_preview_mesh(
    points: &[[f64; 2]],
    extent: f64,
    angle_deg: f64,
) -> PreviewMesh {
    const SEGMENTS: usize = 48;
    let mut vertices = Vec::with_capacity(points.len().saturating_sub(1) * SEGMENTS * 4);
    let mut faces = Vec::with_capacity(points.len().saturating_sub(1) * SEGMENTS);
    let sweep = angle_deg.to_radians();
    for segment in points.windows(2) {
        for step in 0..SEGMENTS {
            let angle_a = sweep * step as f64 / SEGMENTS as f64;
            let angle_b = sweep * (step + 1) as f64 / SEGMENTS as f64;
            let point = |radius: f64, height: f64, angle: f64| {
                scaled_point(
                    [radius * angle.cos(), height, -radius * angle.sin()],
                    extent,
                )
            };
            let base = vertices.len();
            vertices.extend([
                point(segment[0][0], segment[0][1], angle_a),
                point(segment[1][0], segment[1][1], angle_a),
                point(segment[1][0], segment[1][1], angle_b),
                point(segment[0][0], segment[0][1], angle_b),
            ]);
            let first = vertices[base];
            let second = vertices[base + 1];
            let third = vertices[base + 2];
            let ab = [
                second[0] - first[0],
                second[1] - first[1],
                second[2] - first[2],
            ];
            let ac = [
                third[0] - first[0],
                third[1] - first[1],
                third[2] - first[2],
            ];
            faces.push(PreviewFace {
                indices: vec![base, base + 1, base + 2, base + 3],
                normal: normalize([
                    ab[1] * ac[2] - ab[2] * ac[1],
                    ab[2] * ac[0] - ab[0] * ac[2],
                    ab[0] * ac[1] - ab[1] * ac[0],
                ]),
            });
        }
    }
    PreviewMesh { vertices, faces }
}

fn revolved_profile_preview_mesh(profile: PolygonProfile) -> PreviewMesh {
    const SEGMENTS: usize = 48;
    let mut vertices = Vec::with_capacity(profile.points().len() * SEGMENTS * 4);
    let mut faces = Vec::with_capacity(profile.points().len() * SEGMENTS);
    for edge in 0..profile.points().len() {
        let a = profile.points()[edge];
        let b = profile.points()[(edge + 1) % profile.points().len()];
        for segment in 0..SEGMENTS {
            let angle_a = std::f64::consts::TAU * segment as f64 / SEGMENTS as f64;
            let angle_b = std::f64::consts::TAU * (segment + 1) as f64 / SEGMENTS as f64;
            let point = |radius: f64, height: f64, angle: f64| {
                [
                    (radius * angle.cos()) as f32,
                    height as f32,
                    (radius * angle.sin()) as f32,
                ]
            };
            let base = vertices.len();
            vertices.extend([
                point(a[0], a[1], angle_a),
                point(b[0], b[1], angle_a),
                point(b[0], b[1], angle_b),
                point(a[0], a[1], angle_b),
            ]);
            let first = vertices[base];
            let second = vertices[base + 1];
            let third = vertices[base + 2];
            let ab = [
                second[0] - first[0],
                second[1] - first[1],
                second[2] - first[2],
            ];
            let ac = [
                third[0] - first[0],
                third[1] - first[1],
                third[2] - first[2],
            ];
            let normal = normalize([
                ab[1] * ac[2] - ab[2] * ac[1],
                ab[2] * ac[0] - ab[0] * ac[2],
                ab[0] * ac[1] - ab[1] * ac[0],
            ]);
            faces.push(PreviewFace {
                indices: vec![base, base + 1, base + 2, base + 3],
                normal,
            });
        }
    }
    PreviewMesh { vertices, faces }
}

fn sampled_arc_points(radius: f64, arc: ArcFeature) -> Vec<[f64; 2]> {
    let segments = ((arc.sweep_angle_deg.abs() / 4.0).ceil() as usize).clamp(2, 90);
    let start = arc.start_angle_deg.to_radians();
    let sweep = arc.sweep_angle_deg.to_radians();
    (0..=segments)
        .map(|index| {
            let angle = start + sweep * index as f64 / segments as f64;
            [radius * angle.cos(), radius * angle.sin()]
        })
        .collect()
}

fn arc_curve_preview_mesh(radius: f64, arc: ArcFeature, extent: f64) -> PreviewMesh {
    let vertices = sampled_arc_points(radius, arc)
        .into_iter()
        .map(|point| scaled_point([point[0], point[1], 0.0], extent))
        .collect();
    PreviewMesh {
        vertices,
        faces: Vec::new(),
    }
}

fn transform_preview_mesh(
    mesh: &mut PreviewMesh,
    kind: PrimitiveKind,
    parameters: [f64; 3],
    profile: PolygonProfile,
    line: LineFeature,
    open_polyline: OpenPolylineFeature,
    extrusion_direction: [f64; 3],
    transform: TransformParams,
) {
    let extent = preview_model_extent(
        kind,
        parameters,
        profile,
        line,
        open_polyline,
        extrusion_direction,
    );
    let angles = transform.rotation_deg.map(f64::to_radians);
    let (sin_x, cos_x) = angles[0].sin_cos();
    let (sin_y, cos_y) = angles[1].sin_cos();
    let (sin_z, cos_z) = angles[2].sin_cos();
    for vertex in &mut mesh.vertices {
        let mut point = vertex.map(|coordinate| coordinate as f64 * transform.uniform_scale);

        let y = point[1] * cos_x - point[2] * sin_x;
        let z = point[1] * sin_x + point[2] * cos_x;
        point[1] = y;
        point[2] = z;

        let x = point[0] * cos_y + point[2] * sin_y;
        let z = -point[0] * sin_y + point[2] * cos_y;
        point[0] = x;
        point[2] = z;

        let x = point[0] * cos_z - point[1] * sin_z;
        let y = point[0] * sin_z + point[1] * cos_z;
        point[0] = x + transform.translation_mm[0] / extent;
        point[1] = y + transform.translation_mm[1] / extent;
        point[2] += transform.translation_mm[2] / extent;
        for (axis, mirrored) in transform.mirror_axes.into_iter().enumerate() {
            if mirrored {
                point[axis] = -point[axis];
            }
        }
        *vertex = point.map(|coordinate| coordinate as f32);
    }
    let reflection_parity = transform.mirror_axes.into_iter().filter(|on| *on).count() % 2;
    for face in &mut mesh.faces {
        let mut normal = face.normal.map(f64::from);
        let y = normal[1] * cos_x - normal[2] * sin_x;
        let z = normal[1] * sin_x + normal[2] * cos_x;
        normal[1] = y;
        normal[2] = z;
        let x = normal[0] * cos_y + normal[2] * sin_y;
        let z = -normal[0] * sin_y + normal[2] * cos_y;
        normal[0] = x;
        normal[2] = z;
        let x = normal[0] * cos_z - normal[1] * sin_z;
        let y = normal[0] * sin_z + normal[1] * cos_z;
        normal[0] = x;
        normal[1] = y;
        for (axis, mirrored) in transform.mirror_axes.into_iter().enumerate() {
            if mirrored {
                normal[axis] = -normal[axis];
            }
        }
        if reflection_parity == 1 {
            face.indices.reverse();
        }
        face.normal = normalize(normal.map(|coordinate| coordinate as f32));
    }
}

fn preview_extent(
    kind: PrimitiveKind,
    parameters: [f64; 3],
    profile: PolygonProfile,
    line: LineFeature,
    open_polyline: OpenPolylineFeature,
) -> f64 {
    match kind {
        PrimitiveKind::Box => parameters.into_iter().fold(0.0_f64, f64::max),
        PrimitiveKind::Cylinder | PrimitiveKind::Cone => parameters[0].max(parameters[1] * 0.5),
        PrimitiveKind::TruncatedCone => parameters[0].max(parameters[1]).max(parameters[2] * 0.5),
        PrimitiveKind::Ellipsoid => parameters.into_iter().fold(0.0_f64, f64::max),
        PrimitiveKind::Pipe => parameters[0].max(parameters[2] * 0.5),
        PrimitiveKind::Sphere => parameters[0],
        PrimitiveKind::Torus => parameters[0] + parameters[1],
        PrimitiveKind::RingBand => (parameters[0] * 0.5 + parameters[1]).max(parameters[2] * 0.5),
        PrimitiveKind::RoundBrilliant => parameters[0].max(parameters[1]),
        PrimitiveKind::LineCurve | PrimitiveKind::LineSurface => line
            .start_mm
            .into_iter()
            .chain(line.end_mm)
            .map(f64::abs)
            .fold(parameters[0].max(1.0), f64::max),
        PrimitiveKind::OpenPolylineCurve
        | PrimitiveKind::OpenPolylineSurface
        | PrimitiveKind::BezierCurve
        | PrimitiveKind::BezierSurface
        | PrimitiveKind::RevolvedBezierSurface
        | PrimitiveKind::RevolvedSurface => open_polyline
            .points()
            .iter()
            .flatten()
            .map(|value| value.abs())
            .fold(parameters[0].max(1.0), f64::max),
        PrimitiveKind::ArcCurve
        | PrimitiveKind::CircleCurve
        | PrimitiveKind::PlanarCircleSurface => parameters[0].max(1.0),
        PrimitiveKind::ArcSurface => parameters[0].max(parameters[1]).max(1.0),
        PrimitiveKind::EllipseCurve | PrimitiveKind::PlanarEllipseSurface => {
            parameters[0].max(parameters[1]).max(1.0)
        }
        PrimitiveKind::ExtrudedCircle => parameters[0].max(parameters[1] * 0.5).max(1.0),
        PrimitiveKind::ExtrudedEllipse => parameters[0]
            .max(parameters[1])
            .max(parameters[2] * 0.5)
            .max(1.0),
        PrimitiveKind::PolylineCurve | PrimitiveKind::PlanarSurface => profile
            .points()
            .iter()
            .flatten()
            .map(|value| value.abs())
            .fold(1.0, f64::max),
        PrimitiveKind::ExtrudedPolygon => profile
            .points()
            .iter()
            .flatten()
            .map(|value| value.abs())
            .fold(parameters[0], f64::max),
        PrimitiveKind::RevolvedSolid => profile
            .points()
            .iter()
            .flatten()
            .map(|value| value.abs())
            .fold(1.0, f64::max),
    }
}

fn preview_model_extent(
    kind: PrimitiveKind,
    parameters: [f64; 3],
    profile: PolygonProfile,
    line: LineFeature,
    open_polyline: OpenPolylineFeature,
    extrusion_direction: [f64; 3],
) -> f64 {
    let mut extent = preview_extent(kind, parameters, profile, line, open_polyline);
    let (profile, height) = match kind {
        PrimitiveKind::ExtrudedPolygon => (Some(profile), parameters[0]),
        PrimitiveKind::ExtrudedCircle => (Some(circle_profile(parameters[0])), parameters[1]),
        PrimitiveKind::ExtrudedEllipse => (
            Some(ellipse_profile(parameters[0], parameters[1])),
            parameters[2],
        ),
        PrimitiveKind::BezierSurface => (None, parameters[0]),
        _ => (None, 0.0),
    };
    if let Some(profile) = profile {
        let length = extrusion_direction[0]
            .hypot(extrusion_direction[1])
            .hypot(extrusion_direction[2]);
        if length.is_finite() && length > 1e-12 && height.is_finite() {
            let offset = extrusion_direction.map(|component| component / length * height);
            for point in profile.points() {
                extent = extent
                    .max(point[0].abs())
                    .max(point[1].abs())
                    .max((point[0] + offset[0]).abs())
                    .max((point[1] + offset[1]).abs())
                    .max(offset[2].abs());
            }
        }
    }
    if kind == PrimitiveKind::BezierSurface {
        let length = extrusion_direction[0]
            .hypot(extrusion_direction[1])
            .hypot(extrusion_direction[2]);
        if length.is_finite() && length > 1e-12 && parameters[0].is_finite() {
            let offset = extrusion_direction.map(|component| component / length * parameters[0]);
            for point in open_polyline.points() {
                extent = extent
                    .max(point[0].abs())
                    .max(point[1].abs())
                    .max((point[0] + offset[0]).abs())
                    .max((point[1] + offset[1]).abs())
                    .max(offset[2].abs());
            }
        }
    }
    extent.max(1e-6)
}

fn round_brilliant_preview_mesh(parameters: [f64; 3]) -> PreviewMesh {
    const SEGMENTS: usize = 32;
    let diameter = parameters[0];
    let height = parameters[1];
    let extent = diameter.max(height);
    let radius = diameter * 0.5;
    let table_radius = parameters[2] * 0.5;
    let ring_data = [
        (radius * 0.06, 0.0),
        (radius * 0.90, height * 0.43),
        (radius, height * 0.49),
        ((radius + table_radius) * 0.5, height * 0.77),
        (table_radius, height),
    ];
    let mut vertices = Vec::with_capacity(ring_data.len() * SEGMENTS);
    for (ring_radius, ring_height) in ring_data {
        for segment in 0..SEGMENTS {
            let angle = std::f64::consts::TAU * segment as f64 / SEGMENTS as f64;
            vertices.push(scaled_point(
                [
                    ring_radius * angle.cos(),
                    ring_radius * angle.sin(),
                    ring_height - height * 0.5,
                ],
                extent,
            ));
        }
    }

    let mut faces = Vec::with_capacity(SEGMENTS * 8);
    faces.push(preview_face(
        &(0..SEGMENTS).rev().collect::<Vec<_>>(),
        [0.0, 0.0, -1.0],
    ));
    for ring in 0..ring_data.len() - 1 {
        let lower = ring * SEGMENTS;
        let upper = (ring + 1) * SEGMENTS;
        for segment in 0..SEGMENTS {
            let next = (segment + 1) % SEGMENTS;
            faces.push(preview_triangle(
                &vertices,
                [lower + segment, lower + next, upper + next],
            ));
            faces.push(preview_triangle(
                &vertices,
                [lower + segment, upper + next, upper + segment],
            ));
        }
    }
    faces.push(preview_face(
        &(4 * SEGMENTS..5 * SEGMENTS).collect::<Vec<_>>(),
        [0.0, 0.0, 1.0],
    ));
    PreviewMesh { vertices, faces }
}

fn preview_triangle(vertices: &[[f32; 3]], indices: [usize; 3]) -> PreviewFace {
    let a = vertices[indices[0]];
    let b = vertices[indices[1]];
    let c = vertices[indices[2]];
    let ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let ac = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    preview_face(
        &indices,
        [
            ab[1] * ac[2] - ab[2] * ac[1],
            ab[2] * ac[0] - ab[0] * ac[2],
            ab[0] * ac[1] - ab[1] * ac[0],
        ],
    )
}

fn polygon_prism_preview_mesh(
    profile: PolygonProfile,
    height_mm: f64,
    direction: [f64; 3],
) -> PreviewMesh {
    let points = profile.points();
    let count = points.len();
    let length = direction[0].hypot(direction[1]).hypot(direction[2]);
    if !length.is_finite() || length <= 1e-12 || !height_mm.is_finite() {
        return PreviewMesh {
            vertices: Vec::new(),
            faces: Vec::new(),
        };
    }
    let offset = direction.map(|component| component / length * height_mm);
    let extent = vector_extrusion_preview_extent(profile, height_mm, direction);
    let mut vertices = Vec::with_capacity(count * 2);
    for point in points {
        vertices.push(scaled_point([point[0], point[1], 0.0], extent));
    }
    for point in points {
        vertices.push(scaled_point(
            [point[0] + offset[0], point[1] + offset[1], offset[2]],
            extent,
        ));
    }

    let mut faces = Vec::with_capacity(count * 4);
    let orientation = profile.signed_area().signum();
    for index in 0..count {
        let next = (index + 1) % count;
        let dx = points[next][0] - points[index][0];
        let dy = points[next][1] - points[index][1];
        let normal = if orientation > 0.0 {
            [
                dy * offset[2],
                -dx * offset[2],
                dx * offset[1] - dy * offset[0],
            ]
        } else {
            [
                -dy * offset[2],
                dx * offset[2],
                dy * offset[0] - dx * offset[1],
            ]
        };
        faces.push(preview_face(
            &[index, next, count + next, count + index],
            normal.map(|v| v as f32),
        ));
    }

    if let Some(triangles) = triangulate_polygon(points) {
        let top_matches_profile = orientation * offset[2] > 0.0;
        for triangle in triangles {
            let base = [triangle[0], triangle[1], triangle[2]];
            let top = [
                count + triangle[0],
                count + triangle[1],
                count + triangle[2],
            ];
            faces.push(preview_triangle(
                &vertices,
                if top_matches_profile {
                    [base[0], base[2], base[1]]
                } else {
                    base
                },
            ));
            faces.push(preview_triangle(
                &vertices,
                if top_matches_profile {
                    top
                } else {
                    [top[0], top[2], top[1]]
                },
            ));
        }
    }
    PreviewMesh { vertices, faces }
}

fn vector_extrusion_preview_extent(
    profile: PolygonProfile,
    height_mm: f64,
    direction: [f64; 3],
) -> f64 {
    let length = direction[0].hypot(direction[1]).hypot(direction[2]);
    if !length.is_finite() || length <= 1e-12 || !height_mm.is_finite() {
        return 1.0;
    }
    let offset = direction.map(|component| component / length * height_mm);
    profile.points().iter().fold(1e-6_f64, |extent, point| {
        extent
            .max(point[0].abs())
            .max(point[1].abs())
            .max((point[0] + offset[0]).abs())
            .max((point[1] + offset[1]).abs())
            .max(offset[2].abs())
    })
}

fn polyline_curve_preview_mesh(profile: PolygonProfile) -> PreviewMesh {
    let extent = preview_extent(
        PrimitiveKind::PolylineCurve,
        [0.0; 3],
        profile,
        LineFeature::default(),
        OpenPolylineFeature::default(),
    );
    let vertices = profile
        .points()
        .iter()
        .map(|point| scaled_point([point[0], point[1], 0.0], extent))
        .collect();
    PreviewMesh {
        vertices,
        faces: Vec::new(),
    }
}

fn circle_profile(radius_mm: f64) -> PolygonProfile {
    ellipse_profile(radius_mm, radius_mm)
}

fn ellipse_profile(radius_x_mm: f64, radius_y_mm: f64) -> PolygonProfile {
    let mut profile = PolygonProfile {
        point_count: 64,
        points_mm: [[0.0; 2]; super::MAX_PROFILE_POINTS],
    };
    for index in 0..64 {
        let angle = std::f64::consts::TAU * index as f64 / 64.0;
        profile.points_mm[index] = [radius_x_mm * angle.cos(), radius_y_mm * angle.sin()];
    }
    profile
}

fn planar_surface_preview_mesh(profile: PolygonProfile) -> PreviewMesh {
    let points = profile.points();
    let extent = preview_extent(
        PrimitiveKind::PlanarSurface,
        [0.0; 3],
        profile,
        LineFeature::default(),
        OpenPolylineFeature::default(),
    );
    let vertices = points
        .iter()
        .map(|point| scaled_point([point[0], point[1], 0.0], extent))
        .collect::<Vec<_>>();
    let faces = triangulate_polygon(points)
        .unwrap_or_default()
        .into_iter()
        .map(|triangle| preview_triangle(&vertices, triangle))
        .collect();
    PreviewMesh { vertices, faces }
}

fn triangulate_polygon(points: &[[f64; 2]]) -> Option<Vec<[usize; 3]>> {
    const EPSILON: f64 = 1e-10;
    let orientation = super::polygon_signed_area(points).signum();
    if orientation == 0.0 {
        return None;
    }
    let mut remaining = (0..points.len()).collect::<Vec<_>>();
    let mut triangles = Vec::with_capacity(points.len().saturating_sub(2));
    while remaining.len() > 3 {
        let mut removed = false;
        for position in 0..remaining.len() {
            let previous = remaining[(position + remaining.len() - 1) % remaining.len()];
            let current = remaining[position];
            let next = remaining[(position + 1) % remaining.len()];
            let cross = super::polygon_cross(points[previous], points[current], points[next]);
            if cross.abs() <= EPSILON {
                remaining.remove(position);
                removed = true;
                break;
            }
            if cross * orientation <= EPSILON {
                continue;
            }
            let contains_vertex = remaining.iter().copied().any(|candidate| {
                candidate != previous
                    && candidate != current
                    && candidate != next
                    && point_in_triangle(
                        points[candidate],
                        points[previous],
                        points[current],
                        points[next],
                        orientation,
                    )
            });
            if contains_vertex {
                continue;
            }
            if orientation > 0.0 {
                triangles.push([previous, current, next]);
            } else {
                triangles.push([next, current, previous]);
            }
            remaining.remove(position);
            removed = true;
            break;
        }
        if !removed {
            return None;
        }
    }
    let triangle = [remaining[0], remaining[1], remaining[2]];
    let cross = super::polygon_cross(
        points[triangle[0]],
        points[triangle[1]],
        points[triangle[2]],
    );
    if cross.abs() <= EPSILON {
        return None;
    }
    triangles.push(if orientation > 0.0 {
        triangle
    } else {
        [triangle[2], triangle[1], triangle[0]]
    });
    Some(triangles)
}

fn point_in_triangle(
    point: [f64; 2],
    a: [f64; 2],
    b: [f64; 2],
    c: [f64; 2],
    orientation: f64,
) -> bool {
    const EPSILON: f64 = 1e-10;
    super::polygon_cross(a, b, point) * orientation >= -EPSILON
        && super::polygon_cross(b, c, point) * orientation >= -EPSILON
        && super::polygon_cross(c, a, point) * orientation >= -EPSILON
}

fn scaled_point(point: [f64; 3], extent: f64) -> [f32; 3] {
    [
        (point[0] / extent) as f32,
        (point[1] / extent) as f32,
        (point[2] / extent) as f32,
    ]
}

fn box_preview_mesh(dimensions: [f64; 3]) -> PreviewMesh {
    let extent = dimensions.into_iter().fold(0.0_f64, f64::max);
    let half = dimensions.map(|dimension| dimension / extent * 0.5);
    let vertices = [
        [-half[0], -half[1], -half[2]],
        [half[0], -half[1], -half[2]],
        [half[0], half[1], -half[2]],
        [-half[0], half[1], -half[2]],
        [-half[0], -half[1], half[2]],
        [half[0], -half[1], half[2]],
        [half[0], half[1], half[2]],
        [-half[0], half[1], half[2]],
    ]
    .into_iter()
    .map(|point| point.map(|coordinate| coordinate as f32))
    .collect();
    let faces = vec![
        preview_face(&[0, 1, 2, 3], [0.0, 0.0, -1.0]),
        preview_face(&[0, 1, 5, 4], [0.0, -1.0, 0.0]),
        preview_face(&[1, 2, 6, 5], [1.0, 0.0, 0.0]),
        preview_face(&[2, 3, 7, 6], [0.0, 1.0, 0.0]),
        preview_face(&[3, 0, 4, 7], [-1.0, 0.0, 0.0]),
        preview_face(&[4, 5, 6, 7], [0.0, 0.0, 1.0]),
    ];
    PreviewMesh { vertices, faces }
}

fn cylinder_preview_mesh(radius: f64, height: f64) -> PreviewMesh {
    let segments = 40;
    let extent = radius.max(height * 0.5);
    let mut vertices = Vec::with_capacity(segments * 2);
    for z in [-height * 0.5, height * 0.5] {
        for segment in 0..segments {
            let angle = std::f64::consts::TAU * segment as f64 / segments as f64;
            vertices.push(scaled_point(
                [radius * angle.cos(), radius * angle.sin(), z],
                extent,
            ));
        }
    }
    let mut faces = Vec::with_capacity(segments + 2);
    for segment in 0..segments {
        let next = (segment + 1) % segments;
        let angle = std::f64::consts::TAU * (segment as f64 + 0.5) / segments as f64;
        faces.push(preview_face(
            &[segment, next, segments + next, segments + segment],
            [angle.cos() as f32, angle.sin() as f32, 0.0],
        ));
    }
    faces.push(preview_face(
        &(0..segments).rev().collect::<Vec<_>>(),
        [0.0, 0.0, -1.0],
    ));
    faces.push(preview_face(
        &(segments..segments * 2).collect::<Vec<_>>(),
        [0.0, 0.0, 1.0],
    ));
    PreviewMesh { vertices, faces }
}

fn cone_preview_mesh(radius: f64, height: f64) -> PreviewMesh {
    let segments = 40;
    let extent = radius.max(height * 0.5);
    let mut vertices = Vec::with_capacity(segments + 1);
    for segment in 0..segments {
        let angle = std::f64::consts::TAU * segment as f64 / segments as f64;
        vertices.push(scaled_point(
            [radius * angle.cos(), radius * angle.sin(), -height * 0.5],
            extent,
        ));
    }
    let apex = vertices.len();
    vertices.push(scaled_point([0.0, 0.0, height * 0.5], extent));

    let mut faces = Vec::with_capacity(segments + 1);
    for segment in 0..segments {
        let next = (segment + 1) % segments;
        let angle = std::f64::consts::TAU * (segment as f64 + 0.5) / segments as f64;
        faces.push(preview_face(
            &[segment, next, apex],
            [
                angle.cos() as f32,
                angle.sin() as f32,
                (radius / height) as f32,
            ],
        ));
    }
    faces.push(preview_face(
        &(0..segments).rev().collect::<Vec<_>>(),
        [0.0, 0.0, -1.0],
    ));
    PreviewMesh { vertices, faces }
}

fn truncated_cone_preview_mesh(base_radius: f64, top_radius: f64, height: f64) -> PreviewMesh {
    let segments = 40;
    let extent = base_radius.max(top_radius).max(height * 0.5);
    let mut vertices = Vec::with_capacity(segments * 2);
    for (radius, z) in [(base_radius, -height * 0.5), (top_radius, height * 0.5)] {
        for segment in 0..segments {
            let angle = std::f64::consts::TAU * segment as f64 / segments as f64;
            vertices.push(scaled_point(
                [radius * angle.cos(), radius * angle.sin(), z],
                extent,
            ));
        }
    }

    let mut faces = Vec::with_capacity(segments + 2);
    for segment in 0..segments {
        let next = (segment + 1) % segments;
        let angle = std::f64::consts::TAU * (segment as f64 + 0.5) / segments as f64;
        faces.push(preview_face(
            &[segment, next, segments + next, segments + segment],
            [
                angle.cos() as f32,
                angle.sin() as f32,
                ((base_radius - top_radius) / height) as f32,
            ],
        ));
    }
    faces.push(preview_face(
        &(0..segments).rev().collect::<Vec<_>>(),
        [0.0, 0.0, -1.0],
    ));
    faces.push(preview_face(
        &(segments..segments * 2).collect::<Vec<_>>(),
        [0.0, 0.0, 1.0],
    ));
    PreviewMesh { vertices, faces }
}

fn sphere_preview_mesh(radius: f64) -> PreviewMesh {
    let latitude_steps = 14;
    let longitude_steps = 28;
    let mut vertices = vec![
        scaled_point([0.0, 0.0, radius], radius),
        scaled_point([0.0, 0.0, -radius], radius),
    ];
    for latitude in 1..latitude_steps {
        let angle = -std::f64::consts::FRAC_PI_2
            + std::f64::consts::PI * latitude as f64 / latitude_steps as f64;
        for longitude in 0..longitude_steps {
            let around = std::f64::consts::TAU * longitude as f64 / longitude_steps as f64;
            let cos_lat = angle.cos();
            vertices.push(scaled_point(
                [
                    radius * cos_lat * around.cos(),
                    radius * cos_lat * around.sin(),
                    radius * angle.sin(),
                ],
                radius,
            ));
        }
    }

    let ring = |latitude: usize, longitude: usize| {
        2 + latitude * longitude_steps + longitude % longitude_steps
    };
    let mut faces = Vec::new();
    for longitude in 0..longitude_steps {
        let next = (longitude + 1) % longitude_steps;
        let normal = normalize([
            (vertices[ring(0, longitude)][0] + vertices[ring(0, next)][0]) * 0.5,
            (vertices[ring(0, longitude)][1] + vertices[ring(0, next)][1]) * 0.5,
            (vertices[ring(0, longitude)][2] + vertices[ring(0, next)][2] + 1.0) * 0.5,
        ]);
        faces.push(preview_face(
            &[0, ring(0, longitude), ring(0, next)],
            normal,
        ));
        for latitude in 0..latitude_steps - 2 {
            let indices = [
                ring(latitude, longitude),
                ring(latitude + 1, longitude),
                ring(latitude + 1, next),
                ring(latitude, next),
            ];
            faces.push(preview_face(
                &indices,
                face_radial_normal(&vertices, &indices),
            ));
        }
        let last = latitude_steps - 2;
        let normal = normalize([
            (vertices[ring(last, longitude)][0] + vertices[ring(last, next)][0]) * 0.5,
            (vertices[ring(last, longitude)][1] + vertices[ring(last, next)][1]) * 0.5,
            (vertices[ring(last, longitude)][2] + vertices[ring(last, next)][2] - 1.0) * 0.5,
        ]);
        faces.push(preview_face(
            &[1, ring(last, next), ring(last, longitude)],
            normal,
        ));
    }
    PreviewMesh { vertices, faces }
}

fn ellipsoid_preview_mesh(radius_x: f64, radius_y: f64, radius_z: f64) -> PreviewMesh {
    let extent = radius_x.max(radius_y).max(radius_z);
    let mut mesh = sphere_preview_mesh(1.0);
    for vertex in &mut mesh.vertices {
        vertex[0] *= (radius_x / extent) as f32;
        vertex[1] *= (radius_y / extent) as f32;
        vertex[2] *= (radius_z / extent) as f32;
    }
    for face in &mut mesh.faces {
        face.normal = normalize([
            face.normal[0] * (extent / radius_x) as f32,
            face.normal[1] * (extent / radius_y) as f32,
            face.normal[2] * (extent / radius_z) as f32,
        ]);
    }
    mesh
}

fn pipe_preview_mesh(outer_radius: f64, inner_radius: f64, height: f64) -> PreviewMesh {
    let segments = 40;
    let extent = outer_radius.max(height * 0.5);
    let mut vertices = Vec::with_capacity(segments * 4);
    for (radius, z) in [
        (outer_radius, -height * 0.5),
        (outer_radius, height * 0.5),
        (inner_radius, -height * 0.5),
        (inner_radius, height * 0.5),
    ] {
        for segment in 0..segments {
            let angle = std::f64::consts::TAU * segment as f64 / segments as f64;
            vertices.push(scaled_point(
                [radius * angle.cos(), radius * angle.sin(), z],
                extent,
            ));
        }
    }

    let mut faces = Vec::with_capacity(segments * 4);
    for segment in 0..segments {
        let next = (segment + 1) % segments;
        let angle = std::f64::consts::TAU * (segment as f64 + 0.5) / segments as f64;
        let outward = [angle.cos() as f32, angle.sin() as f32, 0.0];
        faces.push(preview_face(
            &[segment, next, segments + next, segments + segment],
            outward,
        ));
        faces.push(preview_face(
            &[
                2 * segments + next,
                2 * segments + segment,
                3 * segments + segment,
                3 * segments + next,
            ],
            [-outward[0], -outward[1], 0.0],
        ));
        faces.push(preview_face(
            &[
                segments + segment,
                segments + next,
                3 * segments + next,
                3 * segments + segment,
            ],
            [0.0, 0.0, 1.0],
        ));
        faces.push(preview_face(
            &[next, segment, 2 * segments + segment, 2 * segments + next],
            [0.0, 0.0, -1.0],
        ));
    }
    PreviewMesh { vertices, faces }
}

fn torus_preview_mesh(major_radius: f64, tube_radius: f64) -> PreviewMesh {
    let major_steps = 40;
    let tube_steps = 16;
    let extent = major_radius + tube_radius;
    let mut vertices = Vec::with_capacity(major_steps * tube_steps);
    for major in 0..major_steps {
        let around = std::f64::consts::TAU * major as f64 / major_steps as f64;
        for tube in 0..tube_steps {
            let cross = std::f64::consts::TAU * tube as f64 / tube_steps as f64;
            let radial = major_radius + tube_radius * cross.cos();
            vertices.push(scaled_point(
                [
                    radial * around.cos(),
                    radial * around.sin(),
                    tube_radius * cross.sin(),
                ],
                extent,
            ));
        }
    }
    let mut faces = Vec::with_capacity(major_steps * tube_steps);
    for major in 0..major_steps {
        let next_major = (major + 1) % major_steps;
        let around = std::f64::consts::TAU * (major as f64 + 0.5) / major_steps as f64;
        for tube in 0..tube_steps {
            let next_tube = (tube + 1) % tube_steps;
            let cross = std::f64::consts::TAU * (tube as f64 + 0.5) / tube_steps as f64;
            let normal = [
                (cross.cos() * around.cos()) as f32,
                (cross.cos() * around.sin()) as f32,
                cross.sin() as f32,
            ];
            faces.push(preview_face(
                &[
                    major * tube_steps + tube,
                    next_major * tube_steps + tube,
                    next_major * tube_steps + next_tube,
                    major * tube_steps + next_tube,
                ],
                normal,
            ));
        }
    }
    PreviewMesh { vertices, faces }
}

fn preview_face(indices: &[usize], normal: [f32; 3]) -> PreviewFace {
    PreviewFace {
        indices: indices.to_vec(),
        normal: normalize(normal),
    }
}

fn face_radial_normal(vertices: &[[f32; 3]], indices: &[usize]) -> [f32; 3] {
    let mut center = [0.0; 3];
    for index in indices {
        for (axis, coordinate) in center.iter_mut().enumerate() {
            *coordinate += vertices[*index][axis] / indices.len() as f32;
        }
    }
    normalize(center)
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn normalize(vector: [f32; 3]) -> [f32; 3] {
    let length = dot(vector, vector).sqrt().max(f32::EPSILON);
    [vector[0] / length, vector[1] / length, vector[2] / length]
}

fn shade(base: [u8; 3], brightness: f32) -> Color32 {
    let channel = |value: u8| ((f32::from(value) * brightness).round() as u8).min(255);
    Color32::from_rgb(channel(base[0]), channel(base[1]), channel(base[2]))
}

#[cfg(test)]
mod preview_tests {
    use super::*;

    #[test]
    fn workplane_clicks_map_back_to_model_coordinates() {
        let model = PrimitiveModel::new(PrimitiveKind::Box, [10.0, 8.0, 6.0]).unwrap();
        let item = SceneItem {
            layer_visible: true,
            layer_locked: false,
            layer_color_rgb: SceneLayerData::default_layer().color_rgb,
            data: SceneObjectData {
                layer_id: DEFAULT_SCENE_LAYER_ID,
                visible: true,
                locked: false,
                name: SceneObjectName::new("Test object").unwrap(),
                group_id: None,
                id: 1,
                model,
            },
            mesh: PreviewMesh {
                vertices: vec![[-5.0, -4.0, 0.0], [5.0, 4.0, 6.0]],
                faces: Vec::new(),
            },
            analysis: None,
        };
        let rect = egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(640.0, 480.0));
        let camera = scene_camera(
            rect,
            std::slice::from_ref(&item),
            ViewportCameraState::for_preset(ViewPreset::Isometric),
        );
        let expected = [3.5, -2.25, 0.0];
        let pointer = camera.project(expected.map(|value| value as f32)).position;
        let actual = camera.workplane_point(pointer).unwrap();
        for (actual, expected) in actual.into_iter().zip(expected) {
            assert!((actual - expected).abs() < 1e-5);
        }
    }

    #[test]
    fn construction_grid_snaps_in_each_orthographic_workplane() {
        let rect = egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(640.0, 480.0));
        for (preset, point, expected) in [
            (ViewPreset::Top, [2.6, -3.4, 7.25], [3.0, -3.0, 7.25]),
            (ViewPreset::Front, [2.6, 7.25, -3.4], [3.0, 7.25, -3.0]),
            (ViewPreset::Right, [7.25, 2.6, -3.4], [7.25, 3.0, -3.0]),
        ] {
            let camera = scene_camera(rect, &[], ViewportCameraState::for_preset(preset));
            let actual = camera.snap_to_grid(point, 1.0);
            for (actual, expected) in actual.into_iter().zip(expected) {
                assert!((actual - expected).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn placement_snaps_to_exact_curve_endpoints_before_grid() {
        let model = PrimitiveModel::new(PrimitiveKind::LineCurve, [0.0; 3]).unwrap();
        let item = SceneItem {
            layer_visible: true,
            layer_locked: false,
            layer_color_rgb: SceneLayerData::default_layer().color_rgb,
            data: SceneObjectData {
                layer_id: DEFAULT_SCENE_LAYER_ID,
                visible: true,
                locked: false,
                name: SceneObjectName::new("Test object").unwrap(),
                group_id: None,
                id: 1,
                model,
            },
            mesh: PreviewMesh {
                vertices: vec![[-5.0, 0.0, 0.0], [5.0, 0.0, 0.0]],
                faces: Vec::new(),
            },
            analysis: None,
        };
        let rect = egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(640.0, 480.0));
        let camera = scene_camera(
            rect,
            std::slice::from_ref(&item),
            ViewportCameraState::for_preset(ViewPreset::Front),
        );
        let endpoint = [5.0, 0.0, 0.0];
        let pointer = camera.project(endpoint).position + Vec2::new(3.0, 4.0);
        let snapped = snapped_placement_point(pointer, camera, &[item], true, ObjectSnapSettings { endpoint: true, midpoint: false, center: false }, 1.0).unwrap();
        assert_eq!(snapped.kind, SnapKind::CurveVertex);
        assert_eq!(snapped.position_mm, endpoint.map(f64::from));
    }

    #[test]
    fn placement_grid_snap_rounds_coordinates_when_curve_snap_misses() {
        let rect = egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(640.0, 480.0));
        let camera = scene_camera(rect, &[], ViewportCameraState::for_preset(ViewPreset::Top));
        let point = [2.6, -3.4, 0.0];
        let pointer = camera.project(point.map(|value| value as f32)).position;
        let snapped = snapped_placement_point(pointer, camera, &[], true, ObjectSnapSettings::default(), 1.0).unwrap();
        assert_eq!(snapped.kind, SnapKind::Grid);
        assert_eq!(snapped.position_mm, [3.0, -3.0, 0.0]);
    }

    #[test]
    fn transform_grid_snap_respects_axis_and_plane_constraints() {
        let rect = egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(640.0, 480.0));
        let camera = scene_camera(rect, &[], ViewportCameraState::for_preset(ViewPreset::Top));
        let selected = BTreeSet::new();
        let anchor = [0.4, 0.4, 8.0];

        let (free_delta, free_snap) = snapped_transform_delta(
            anchor,
            [0.3, 0.3, 0.0],
            camera,
            &[],
            &selected,
            true,
            ObjectSnapSettings::default(),
            1.0,
            camera.drag_constraint_axes(),
        );
        assert_eq!(free_snap, SnapKind::Grid);
        assert!((free_delta[0] - 0.6).abs() < 1e-8);
        assert!((free_delta[1] - 0.6).abs() < 1e-8);
        assert_eq!(free_delta[2], 0.0);

        let (axis_delta, axis_snap) = snapped_transform_delta(
            anchor,
            [0.3, 0.0, 0.0],
            camera,
            &[],
            &selected,
            true,
            ObjectSnapSettings::default(),
            1.0,
            Some([true, false, false]),
        );
        assert_eq!(axis_snap, SnapKind::Grid);
        assert!((axis_delta[0] - 0.6).abs() < 1e-8);
        assert_eq!(axis_delta[1], 0.0);
        assert_eq!(axis_delta[2], 0.0);

        let (plane_delta, plane_snap) = snapped_transform_delta(
            anchor,
            [0.3, 0.3, 0.0],
            camera,
            &[],
            &selected,
            true,
            ObjectSnapSettings::default(),
            1.0,
            Some([true, true, false]),
        );
        assert_eq!(plane_snap, SnapKind::Grid);
        assert!((plane_delta[0] - 0.6).abs() < 1e-8);
        assert!((plane_delta[1] - 0.6).abs() < 1e-8);
        assert_eq!(plane_delta[2], 0.0);
    }

    #[test]
    fn transform_curve_snap_targets_unselected_curve_vertices() {
        let curve_item = |id, vertex| SceneItem {
            layer_visible: true,
            layer_locked: false,
            layer_color_rgb: SceneLayerData::default_layer().color_rgb,
            data: SceneObjectData {
                layer_id: DEFAULT_SCENE_LAYER_ID,
                visible: true,
                locked: false,
                name: SceneObjectName::new("Test object").unwrap(),
                group_id: None,
                id,
                model: PrimitiveModel::new(PrimitiveKind::LineCurve, [0.0; 3]).unwrap(),
            },
            mesh: PreviewMesh {
                vertices: vec![vertex, vertex],
                faces: Vec::new(),
            },
            analysis: None,
        };
        let objects = vec![
            curve_item(1, [1.8, 1.8, 4.0]),
            curve_item(2, [2.0, 2.0, 5.0]),
        ];
        let selected = BTreeSet::from([1]);
        let rect = egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(640.0, 480.0));
        let camera = scene_camera(rect, &[], ViewportCameraState::for_preset(ViewPreset::Top));
        let (delta, snap_kind) = snapped_transform_delta(
            [0.4, 0.4, 4.0],
            [1.4, 1.4, 0.0],
            camera,
            &objects,
            &selected,
            true,
            ObjectSnapSettings { endpoint: true, midpoint: false, center: false },
            1.0,
            camera.drag_constraint_axes(),
        );

        assert_eq!(snap_kind, SnapKind::CurveVertex);
        assert!((delta[0] - 1.6).abs() < 1e-6);
        assert!((delta[1] - 1.6).abs() < 1e-6);
        assert_eq!(delta[2], 0.0);
    }

    #[test]
    fn custom_view_curve_snap_preserves_the_active_drag_plane() {
        let rect = egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(640.0, 480.0));
        let camera = scene_camera(
            rect,
            &[],
            ViewportCameraState::for_preset(ViewPreset::Custom),
        );
        let reference = [1.25, -2.5, 3.75];
        let curve_vertex = [-4.0, 5.0, 7.0];
        let snapped = camera.point_on_drag_plane(reference, curve_vertex);
        let target_screen = camera
            .project(curve_vertex.map(|value| value as f32))
            .position;
        let snapped_screen = camera.project(snapped.map(|value| value as f32)).position;

        assert!(target_screen.distance(snapped_screen) < 1e-4);
        let reference_depth = dot(reference.map(|value| value as f32), camera.camera);
        let snapped_depth = dot(snapped.map(|value| value as f32), camera.camera);
        assert!((reference_depth - snapped_depth).abs() < 1e-4);
    }

    #[test]
    fn gumball_handles_pick_and_translate_along_a_world_axis() {
        let rect = egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(640.0, 480.0));
        let camera = scene_camera(
            rect,
            &[],
            ViewportCameraState::for_preset(ViewPreset::Front),
        );
        let origin = [0.0, 0.0, 0.0];
        let (start, end) = camera.gumball_axis_segment(origin, 0).unwrap();
        let handle_point = start + (end - start) * 0.7;
        assert_eq!(gumball_axis_at(camera, origin, handle_point), Some(0));
        assert_eq!(gumball_axis_at(camera, origin, start), None);

        let unit_axis =
            camera.project([1.0, 0.0, 0.0]).position - camera.project([0.0, 0.0, 0.0]).position;
        let screen_drag = unit_axis * 3.5;
        let amount = camera.gumball_axis_delta(0, screen_drag).unwrap();
        assert!((amount - 3.5).abs() < 1e-5);
        assert!(camera.gumball_axis_segment(origin, 1).is_none());
    }

    #[test]
    fn move_gumball_plane_handles_pick_and_constrain_to_the_visible_plane() {
        let rect = egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(640.0, 480.0));
        let camera = scene_camera(rect, &[], ViewportCameraState::for_preset(ViewPreset::Top));
        let origin = [0.0, 0.0, 0.0];
        let center = camera.project(origin).position;
        let radius = (58.0 / camera.scale).clamp(1.0, 100_000.0);
        let x_axis = camera.project([radius, 0.0, 0.0]).position - center;
        let y_axis = camera.project([0.0, radius, 0.0]).position - center;
        let pointer = center + x_axis * 0.5 + y_axis * 0.5;

        assert!(camera.gumball_plane_quad(origin, 0, 1).is_some());
        assert_eq!(gumball_plane_at(camera, origin, pointer), Some((0, 1)));
        assert_eq!(
            gumball_handle_at(camera, origin, GumballMode::Move, pointer),
            Some(GumballHandle::MovePlane(0, 1))
        );
        assert!(camera.gumball_plane_quad(origin, 0, 2).is_none());

        let x_per_mm = camera.project([1.0, 0.0, 0.0]).position - center;
        let y_per_mm = camera.project([0.0, 1.0, 0.0]).position - center;
        let screen_delta = x_per_mm * 2.5 - y_per_mm * 3.0;
        let delta = camera.gumball_plane_delta(0, 1, screen_delta).unwrap();
        assert!((delta[0] - 2.5).abs() < 1e-5);
        assert!((delta[1] + 3.0).abs() < 1e-5);
        assert_eq!(delta[2], 0.0);
    }

    #[test]
    fn rotation_and_scale_gumball_handles_map_pointer_drags() {
        let rect = egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(640.0, 480.0));
        let camera = scene_camera(rect, &[], ViewportCameraState::for_preset(ViewPreset::Top));
        let origin = [0.0, 0.0, 0.0];
        assert!(gumball_rotation_ring_points(camera, origin, 0, 64).is_none());
        let z_ring = gumball_rotation_ring_points(camera, origin, 2, 64).unwrap();
        let pointer_on_ring = z_ring[8];
        assert_eq!(
            gumball_handle_at(camera, origin, GumballMode::Rotate, pointer_on_ring),
            Some(GumballHandle::RotateAxis(2))
        );
        let radius_mm = (58.0 / camera.scale).clamp(1.0, 100_000.0);
        let start = camera.project([radius_mm, 0.0, 0.0]).position;
        let end = camera.project([0.0, radius_mm, 0.0]).position;
        let start_angle = camera.gumball_rotation_angle(origin, 2, start).unwrap();
        let end_angle = camera.gumball_rotation_angle(origin, 2, end).unwrap();
        assert!((f64::from(end_angle - start_angle).to_degrees() - 90.0).abs() < 1e-4);

        let axis_screen =
            camera.project([1.0, 0.0, 0.0]).position - camera.project([0.0, 0.0, 0.0]).position;
        let factor = camera
            .gumball_scale_factor(0, axis_screen.normalized() * 58.0)
            .unwrap();
        assert!((factor - 2.0).abs() < 1e-5);
    }

    #[test]
    fn viewport_window_selection_contains_objects_and_crossing_selects_intersections() {
        let make_item = |id: u64, low: [f32; 2], high: [f32; 2]| SceneItem {
            layer_visible: true,
            layer_locked: false,
            layer_color_rgb: SceneLayerData::default_layer().color_rgb,
            data: SceneObjectData {
                layer_id: DEFAULT_SCENE_LAYER_ID,
                visible: true,
                locked: false,
                name: SceneObjectName::new("Test object").unwrap(),
                group_id: None,
                id,
                model: PrimitiveModel::new(PrimitiveKind::PlanarSurface, [0.0; 3]).unwrap(),
            },
            mesh: PreviewMesh {
                vertices: vec![
                    [low[0], low[1], 0.0],
                    [high[0], low[1], 0.0],
                    [high[0], high[1], 0.0],
                    [low[0], high[1], 0.0],
                ],
                faces: vec![PreviewFace {
                    indices: vec![0, 1, 2, 3],
                    normal: [0.0, 0.0, 1.0],
                }],
            },
            analysis: None,
        };
        let items = vec![
            make_item(1, [-20.0, -20.0], [-10.0, -10.0]),
            make_item(2, [10.0, 10.0], [20.0, 20.0]),
        ];
        let rect = egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(640.0, 480.0));
        let camera = scene_camera(
            rect,
            &items,
            ViewportCameraState::for_preset(ViewPreset::Isometric),
        );
        let points: Vec<_> = items[0]
            .mesh
            .vertices
            .iter()
            .map(|point| camera.project(*point).position)
            .collect();
        let bounds = points.iter().fold(
            egui::Rect::from_min_max(
                Pos2::new(f32::INFINITY, f32::INFINITY),
                Pos2::new(f32::NEG_INFINITY, f32::NEG_INFINITY),
            ),
            |bounds, point| {
                egui::Rect::from_min_max(
                    Pos2::new(bounds.min.x.min(point.x), bounds.min.y.min(point.y)),
                    Pos2::new(bounds.max.x.max(point.x), bounds.max.y.max(point.y)),
                )
            },
        );
        let window = bounds.expand(5.0);
        assert_eq!(
            select_scene_objects_in_rect(&items, camera, window, true),
            [1]
        );

        let partial = egui::Rect::from_min_max(window.min, bounds.center() + Vec2::new(1.0, 1.0));
        assert!(select_scene_objects_in_rect(&items, camera, partial, true).is_empty());
        assert_eq!(
            select_scene_objects_in_rect(&items, camera, partial, false),
            [1]
        );
    }

    #[test]
    fn viewport_picking_selects_the_scene_object_under_the_pointer() {
        let model = PrimitiveModel::new(PrimitiveKind::PlanarSurface, [0.0; 3]).unwrap();
        let item = SceneItem {
            layer_visible: true,
            layer_locked: false,
            layer_color_rgb: SceneLayerData::default_layer().color_rgb,
            data: SceneObjectData {
                layer_id: DEFAULT_SCENE_LAYER_ID,
                visible: true,
                locked: false,
                name: SceneObjectName::new("Test object").unwrap(),
                group_id: None,
                id: 17,
                model,
            },
            mesh: PreviewMesh {
                vertices: vec![[-5.0, -5.0, 0.0], [5.0, -5.0, 0.0], [0.0, 5.0, 0.0]],
                faces: vec![PreviewFace {
                    indices: vec![0, 1, 2],
                    normal: [0.0, 0.0, 1.0],
                }],
            },
            analysis: None,
        };
        let rect = egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(640.0, 480.0));
        let camera = scene_camera(
            rect,
            std::slice::from_ref(&item),
            ViewportCameraState::for_preset(ViewPreset::Isometric),
        );
        let pointer = camera.project([0.0, 0.0, 0.0]).position;
        assert_eq!(
            pick_scene_object(std::slice::from_ref(&item), pointer, camera),
            Some(17)
        );
        assert_eq!(
            pick_scene_object(std::slice::from_ref(&item), Pos2::new(20.0, 20.0), camera),
            None
        );
    }

    #[test]
    fn front_and_right_viewports_place_on_their_own_construction_planes() {
        let model = PrimitiveModel::new(PrimitiveKind::Box, [10.0, 8.0, 6.0]).unwrap();
        let item = SceneItem {
            layer_visible: true,
            layer_locked: false,
            layer_color_rgb: SceneLayerData::default_layer().color_rgb,
            data: SceneObjectData {
                layer_id: DEFAULT_SCENE_LAYER_ID,
                visible: true,
                locked: false,
                name: SceneObjectName::new("Test object").unwrap(),
                group_id: None,
                id: 1,
                model,
            },
            mesh: PreviewMesh {
                vertices: vec![[-5.0, -4.0, 0.0], [5.0, 4.0, 6.0]],
                faces: Vec::new(),
            },
            analysis: None,
        };
        let rect = egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(640.0, 480.0));
        for (preset, expected) in [
            (ViewPreset::Front, [2.5, 0.0, 3.25]),
            (ViewPreset::Right, [0.0, 2.5, 3.25]),
        ] {
            let camera = scene_camera(
                rect,
                std::slice::from_ref(&item),
                ViewportCameraState::for_preset(preset),
            );
            let pointer = camera.project(expected.map(|value| value as f32)).position;
            let actual = camera.placement_point(pointer).unwrap();
            for (actual, expected) in actual.into_iter().zip(expected) {
                assert!((actual - expected).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn front_view_drag_moves_along_x_and_z() {
        let model = PrimitiveModel::new(PrimitiveKind::Box, [10.0, 8.0, 6.0]).unwrap();
        let item = SceneItem {
            layer_visible: true,
            layer_locked: false,
            layer_color_rgb: SceneLayerData::default_layer().color_rgb,
            data: SceneObjectData {
                layer_id: DEFAULT_SCENE_LAYER_ID,
                visible: true,
                locked: false,
                name: SceneObjectName::new("Test object").unwrap(),
                group_id: None,
                id: 1,
                model,
            },
            mesh: PreviewMesh {
                vertices: vec![[-5.0, -4.0, 0.0], [5.0, 4.0, 6.0]],
                faces: Vec::new(),
            },
            analysis: None,
        };
        let rect = egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(640.0, 480.0));
        let camera = scene_camera(
            rect,
            std::slice::from_ref(&item),
            ViewportCameraState::for_preset(ViewPreset::Front),
        );
        let delta = camera.drag_delta(Vec2::new(20.0, -10.0)).unwrap();
        assert!(delta[0] > 0.0);
        assert!(delta[1].abs() < 1e-6);
        assert!(delta[2] > 0.0);
    }

    #[test]
    fn group_translation_moves_only_selected_scene_objects() {
        let mut items = (1..=3)
            .map(|id| SceneItem {
                layer_visible: true,
                layer_locked: false,
                layer_color_rgb: SceneLayerData::default_layer().color_rgb,
                data: SceneObjectData {
                    layer_id: DEFAULT_SCENE_LAYER_ID,
                    visible: true,
                    locked: false,
                    name: SceneObjectName::new("Test object").unwrap(),
                    group_id: None,
                    id,
                    model: PrimitiveModel::new(PrimitiveKind::Box, [10.0, 8.0, 6.0]).unwrap(),
                },
                mesh: PreviewMesh {
                    vertices: vec![[0.0, 0.0, 0.0]],
                    faces: Vec::new(),
                },
                analysis: None,
            })
            .collect::<Vec<_>>();
        let selected = BTreeSet::from([1, 3]);

        assert_eq!(
            translate_scene_items(&mut items, &selected, [2.0, -1.0, 3.0]),
            2
        );
        assert_eq!(
            items[0].data.model.transform.translation_mm,
            [2.0, -1.0, 3.0]
        );
        assert_eq!(items[0].mesh.vertices[0], [2.0, -1.0, 3.0]);
        assert_eq!(items[1].data.model.transform.translation_mm, [0.0; 3]);
        assert_eq!(
            items[2].data.model.transform.translation_mm,
            [2.0, -1.0, 3.0]
        );
    }

    #[test]
    fn group_rotation_and_scale_compose_about_the_shared_pivot() {
        let original = TransformParams {
            translation_mm: [5.0, 0.0, 0.0],
            rotation_deg: [0.0, 0.0, 30.0],
            uniform_scale: 1.25,
            ..TransformParams::IDENTITY
        };
        let rotated =
            transform_about_world_pivot(original, [2.5, 0.0, 0.0], [0.0, 0.0, 90.0], 1.0).unwrap();
        for (actual, expected) in rotated.translation_mm.into_iter().zip([2.5, 2.5, 0.0]) {
            assert!((actual - expected).abs() < 1e-9);
        }
        let expected_rotation = multiply_rotation_matrices(
            rotation_matrix_from_euler([0.0, 0.0, 90.0]),
            rotation_matrix_from_euler(original.rotation_deg),
        );
        let actual_rotation = rotation_matrix_from_euler(rotated.rotation_deg);
        for (actual, expected) in actual_rotation
            .iter()
            .flatten()
            .zip(expected_rotation.iter().flatten())
        {
            assert!((actual - expected).abs() < 1e-9);
        }

        let mixed_axis_delta = [13.0, -7.0, 22.0];
        let mixed_axis_result =
            transform_about_world_pivot(original, [2.5, 0.0, 0.0], mixed_axis_delta, 1.0).unwrap();
        let expected_mixed_rotation = multiply_rotation_matrices(
            rotation_matrix_from_euler(mixed_axis_delta),
            rotation_matrix_from_euler(original.rotation_deg),
        );
        let actual_mixed_rotation = rotation_matrix_from_euler(mixed_axis_result.rotation_deg);
        for (actual, expected) in actual_mixed_rotation
            .iter()
            .flatten()
            .zip(expected_mixed_rotation.iter().flatten())
        {
            assert!((actual - expected).abs() < 1e-9);
        }

        let scaled = transform_about_world_pivot(original, [2.5, 0.0, 0.0], [0.0; 3], 2.0).unwrap();
        assert_eq!(scaled.translation_mm, [7.5, 0.0, 0.0]);
        assert_eq!(scaled.uniform_scale, 2.5);
    }

    #[test]
    fn rotated_and_scaled_group_models_survive_scene_save_and_reopen() {
        let models = [
            PrimitiveModel::new(PrimitiveKind::Box, [8.0, 6.0, 2.0]).unwrap(),
            PrimitiveModel::new(PrimitiveKind::Sphere, [3.0, 0.0, 0.0]).unwrap(),
        ];
        let pivot = [4.0, 0.0, 0.0];
        let transformed = models
            .into_iter()
            .enumerate()
            .map(|(index, model)| {
                let transform = transform_about_world_pivot(
                    TransformParams {
                        translation_mm: [index as f64 * 8.0, 0.0, 0.0],
                        ..model.transform
                    },
                    pivot,
                    [0.0, 0.0, 45.0],
                    1.5,
                )
                .unwrap();
                SceneObjectData {
                    layer_id: DEFAULT_SCENE_LAYER_ID,
                    visible: true,
                    locked: false,
                    name: SceneObjectName::new("Test object").unwrap(),
                    group_id: None,
                    id: index as u64 + 1,
                    model: model.with_transform(transform).unwrap(),
                }
            })
            .collect();
        let scene = SceneDocument {
            next_layer_id: DEFAULT_SCENE_LAYER_ID + 1,
            active_layer_id: DEFAULT_SCENE_LAYER_ID,
            layers: vec![SceneLayerData::default_layer()],
            next_object_id: 3,
            next_group_id: 1,
            objects: transformed,
        };
        let reopened = SceneDocument::parse(&scene.serialize().unwrap()).unwrap();
        assert_eq!(reopened, scene);
    }

    #[test]
    fn selected_group_rotation_is_atomic_and_undoable() {
        let mut app = CadApp::new();
        app.scene_objects = [
            (1, PrimitiveKind::Box, [0.0, 0.0, 0.0]),
            (2, PrimitiveKind::Sphere, [10.0, 0.0, 0.0]),
            (3, PrimitiveKind::Cylinder, [20.0, 0.0, 0.0]),
        ]
        .into_iter()
        .map(|(id, kind, translation_mm)| {
            let model = PrimitiveModel::new(kind, kind.defaults())
                .unwrap()
                .with_transform(TransformParams {
                    translation_mm,
                    ..TransformParams::IDENTITY
                })
                .unwrap();
            scene_item_from_model(SceneObjectData {
                layer_id: DEFAULT_SCENE_LAYER_ID,
                visible: true,
                locked: false,
                name: SceneObjectName::new("Test object").unwrap(),
                group_id: None,
                id,
                model,
            })
        })
        .collect();
        app.selected_object_id = Some(1);
        app.selected_object_ids = BTreeSet::from([1, 2]);

        assert_eq!(
            app.transform_selected_scene_objects([0.0, 0.0, 90.0], 1.0)
                .unwrap(),
            2
        );
        assert_eq!(
            app.scene_objects[0].data.model.transform.translation_mm,
            [5.0, -5.0, 0.0]
        );
        assert_eq!(
            app.scene_objects[1].data.model.transform.translation_mm,
            [5.0, 5.0, 0.0]
        );
        assert_eq!(
            app.scene_objects[2].data.model.transform.translation_mm,
            [20.0, 0.0, 0.0]
        );
        assert_eq!(app.undo_stack.len(), 1);

        app.undo_scene_edit();
        assert_eq!(
            app.scene_objects[0].data.model.transform.rotation_deg,
            [0.0; 3]
        );
        assert_eq!(
            app.scene_objects[0].data.model.transform.translation_mm,
            [0.0; 3]
        );
        assert_eq!(
            app.scene_objects[1].data.model.transform.translation_mm,
            [10.0, 0.0, 0.0]
        );
        app.redo_scene_edit();
        assert_eq!(
            app.scene_objects[0].data.model.transform.translation_mm,
            [5.0, -5.0, 0.0]
        );
        assert_eq!(
            app.scene_objects[1].data.model.transform.translation_mm,
            [5.0, 5.0, 0.0]
        );
    }

    #[test]
    fn mirrored_group_transform_uses_visible_world_coordinates() {
        let mirrored = TransformParams {
            translation_mm: [5.0, 0.0, 0.0],
            mirror_axes: [true, false, false],
            ..TransformParams::IDENTITY
        };
        let rotated =
            transform_about_world_pivot(mirrored, [-5.0, 0.0, 0.0], [0.0, 0.0, 90.0], 1.0).unwrap();
        let result_rotation = rotation_matrix_from_euler(rotated.rotation_deg);
        let expected_rotation = rotation_matrix_from_euler([0.0, 0.0, -90.0]);
        for (actual, expected) in result_rotation
            .iter()
            .flatten()
            .zip(expected_rotation.iter().flatten())
        {
            assert!((actual - expected).abs() < 1e-9);
        }

        let mut items = vec![SceneItem {
            layer_visible: true,
            layer_locked: false,
            layer_color_rgb: SceneLayerData::default_layer().color_rgb,
            data: SceneObjectData {
                layer_id: DEFAULT_SCENE_LAYER_ID,
                visible: true,
                locked: false,
                name: SceneObjectName::new("Test object").unwrap(),
                group_id: None,
                id: 1,
                model: PrimitiveModel::new(PrimitiveKind::Box, [2.0, 2.0, 2.0])
                    .unwrap()
                    .with_transform(mirrored)
                    .unwrap(),
            },
            mesh: PreviewMesh {
                vertices: vec![[-5.0, 0.0, 0.0]],
                faces: Vec::new(),
            },
            analysis: None,
        }];
        assert_eq!(
            scene_selection_origin(&items, &BTreeSet::from([1])),
            Some([-5.0, 0.0, 0.0])
        );
        assert!(translate_scene_item(&mut items[0], [2.0, 0.0, 0.0]));
        assert_eq!(
            items[0].data.model.transform.translation_mm,
            [3.0, 0.0, 0.0]
        );
        assert_eq!(items[0].mesh.vertices[0], [-3.0, 0.0, 0.0]);

        let edit = SceneEdit::Move {
            deltas: vec![(1, [2.0, 0.0, 0.0])],
        };
        edit.apply(&mut items, false);
        assert_eq!(
            items[0].data.model.transform.translation_mm,
            [5.0, 0.0, 0.0]
        );
        assert_eq!(items[0].mesh.vertices[0], [-5.0, 0.0, 0.0]);
    }

    #[test]
    fn scene_move_history_undoes_and_redoes_group_translation() {
        let mut items = (1..=3)
            .map(|id| SceneItem {
                layer_visible: true,
                layer_locked: false,
                layer_color_rgb: SceneLayerData::default_layer().color_rgb,
                data: SceneObjectData {
                    layer_id: DEFAULT_SCENE_LAYER_ID,
                    visible: true,
                    locked: false,
                    name: SceneObjectName::new("Test object").unwrap(),
                    group_id: None,
                    id,
                    model: PrimitiveModel::new(PrimitiveKind::Box, [10.0, 8.0, 6.0]).unwrap(),
                },
                mesh: PreviewMesh {
                    vertices: vec![[0.0, 0.0, 0.0]],
                    faces: Vec::new(),
                },
                analysis: None,
            })
            .collect::<Vec<_>>();
        let edit = SceneEdit::Move {
            deltas: vec![(1, [2.0, -1.0, 3.0]), (3, [-4.0, 0.5, 1.0])],
        };

        edit.apply(&mut items, true);
        assert_eq!(
            items[0].data.model.transform.translation_mm,
            [2.0, -1.0, 3.0]
        );
        assert_eq!(items[0].mesh.vertices[0], [2.0, -1.0, 3.0]);
        assert_eq!(items[1].data.model.transform.translation_mm, [0.0; 3]);
        assert_eq!(
            items[2].data.model.transform.translation_mm,
            [-4.0, 0.5, 1.0]
        );

        edit.apply(&mut items, false);
        assert_eq!(items[0].data.model.transform.translation_mm, [0.0; 3]);
        assert_eq!(items[0].mesh.vertices[0], [0.0; 3]);
        assert_eq!(items[2].data.model.transform.translation_mm, [0.0; 3]);

        edit.apply(&mut items, true);
        assert_eq!(
            items[0].data.model.transform.translation_mm,
            [2.0, -1.0, 3.0]
        );
        assert_eq!(
            items[2].data.model.transform.translation_mm,
            [-4.0, 0.5, 1.0]
        );
    }

    #[test]
    fn scene_add_delete_and_replace_history_restores_models_and_order() {
        let first = SceneObjectData {
            layer_id: DEFAULT_SCENE_LAYER_ID,
            visible: true,
            locked: false,
            name: SceneObjectName::new("Test object").unwrap(),
            group_id: None,
            id: 1,
            model: PrimitiveModel::new(PrimitiveKind::Box, [10.0, 8.0, 6.0]).unwrap(),
        };
        let second = SceneObjectData {
            layer_id: DEFAULT_SCENE_LAYER_ID,
            visible: true,
            locked: false,
            name: SceneObjectName::new("Test object").unwrap(),
            group_id: None,
            id: 2,
            model: PrimitiveModel::new(PrimitiveKind::Sphere, [4.0, 0.0, 0.0]).unwrap(),
        };
        let third = SceneObjectData {
            layer_id: DEFAULT_SCENE_LAYER_ID,
            visible: true,
            locked: false,
            name: SceneObjectName::new("Test object").unwrap(),
            group_id: None,
            id: 3,
            model: PrimitiveModel::new(PrimitiveKind::Cylinder, [3.0, 8.0, 0.0]).unwrap(),
        };
        let mut items = vec![scene_item_from_model(first), scene_item_from_model(second)];

        let deleted = SceneEdit::Delete {
            index: 1,
            object: second,
        };
        deleted.apply(&mut items, true);
        assert_eq!(
            items.iter().map(|item| item.data.id).collect::<Vec<_>>(),
            [1]
        );
        deleted.apply(&mut items, false);
        assert_eq!(
            items.iter().map(|item| item.data.id).collect::<Vec<_>>(),
            [1, 2]
        );

        let added = SceneEdit::Add {
            index: 1,
            object: third,
        };
        added.apply(&mut items, true);
        assert_eq!(
            items.iter().map(|item| item.data.id).collect::<Vec<_>>(),
            [1, 3, 2]
        );
        added.apply(&mut items, false);
        assert_eq!(
            items.iter().map(|item| item.data.id).collect::<Vec<_>>(),
            [1, 2]
        );

        let replaced = SceneEdit::Replace {
            before: first,
            after: SceneObjectData {
                layer_id: DEFAULT_SCENE_LAYER_ID,
                visible: true,
                locked: false,
                name: SceneObjectName::new("Test object").unwrap(),
                group_id: None,
                id: 1,
                model: PrimitiveModel::new(PrimitiveKind::Box, [20.0, 12.0, 5.0]).unwrap(),
            },
        };
        replaced.apply(&mut items, true);
        assert_eq!(items[0].data.model.values(), [20.0, 12.0, 5.0]);
        replaced.apply(&mut items, false);
        assert_eq!(items[0].data.model.values(), [10.0, 8.0, 6.0]);

        let first_transformed = SceneObjectData {
            layer_id: DEFAULT_SCENE_LAYER_ID,
            visible: true,
            locked: false,
            name: SceneObjectName::new("Test object").unwrap(),
            group_id: None,
            id: first.id,
            model: first
                .model
                .with_transform(TransformParams {
                    rotation_deg: [0.0, 0.0, 45.0],
                    ..first.model.transform
                })
                .unwrap(),
        };
        let second_transformed = SceneObjectData {
            layer_id: DEFAULT_SCENE_LAYER_ID,
            visible: true,
            locked: false,
            name: SceneObjectName::new("Test object").unwrap(),
            group_id: None,
            id: second.id,
            model: second
                .model
                .with_transform(TransformParams {
                    uniform_scale: 1.5,
                    ..second.model.transform
                })
                .unwrap(),
        };
        let group_transform = SceneEdit::ReplaceMany {
            changes: vec![(first, first_transformed), (second, second_transformed)],
        };
        group_transform.apply(&mut items, true);
        assert_eq!(items[0].data.model.transform.rotation_deg[2], 45.0);
        assert_eq!(items[1].data.model.transform.uniform_scale, 1.5);
        group_transform.apply(&mut items, false);
        assert_eq!(items[0].data.model.transform.rotation_deg, [0.0; 3]);
        assert_eq!(items[1].data.model.transform.uniform_scale, 1.0);
    }

    #[test]
    fn layer_assignment_updates_scene_and_undo_redo() {
        let model = PrimitiveModel::new(PrimitiveKind::Box, [10.0, 8.0, 6.0]).unwrap();
        let mut app = CadApp::new();
        app.scene_layers.push(SceneLayerData {
            id: 2,
            name: "Gemstones".into(),
            color_rgb: [88, 172, 222],
            visible: true,
            locked: false,
        });
        app.next_scene_layer_id = 3;
        app.active_layer_id = 2;
        app.scene_objects = vec![scene_item_from_model(SceneObjectData::new(1, model))];
        app.sync_scene_layer_state();
        app.selected_object_id = Some(1);
        app.selected_object_ids = BTreeSet::from([1]);

        app.assign_selection_to_active_layer();
        assert_eq!(app.scene_objects[0].data.layer_id, 2);
        assert_eq!(app.scene_objects[0].layer_color_rgb, [88, 172, 222]);
        assert_eq!(app.undo_stack.len(), 1);

        app.undo_scene_edit();
        assert_eq!(app.scene_objects[0].data.layer_id, DEFAULT_SCENE_LAYER_ID);
        app.redo_scene_edit();
        assert_eq!(app.scene_objects[0].data.layer_id, 2);
    }

    #[test]
    fn select_by_layer_replaces_selection_with_visible_unlocked_objects() {
        let model = PrimitiveModel::new(PrimitiveKind::Box, [10.0, 8.0, 6.0]).unwrap();
        let mut app = CadApp::new();
        app.scene_layers.extend([
            SceneLayerData {
                id: 2,
                name: "Metal".into(),
                color_rgb: [88, 172, 222],
                visible: true,
                locked: false,
            },
            SceneLayerData {
                id: 3,
                name: "Hidden".into(),
                color_rgb: [191, 132, 219],
                visible: false,
                locked: false,
            },
            SceneLayerData {
                id: 4,
                name: "Locked".into(),
                color_rgb: [101, 196, 148],
                visible: true,
                locked: true,
            },
        ]);
        app.scene_objects = vec![
            scene_item_from_model(SceneObjectData::in_layer(1, model, 2)),
            scene_item_from_model(SceneObjectData::in_layer(2, model, 2)),
            scene_item_from_model(SceneObjectData::in_layer(3, model, 3)),
            scene_item_from_model(SceneObjectData::in_layer(4, model, 4)),
        ];
        app.sync_scene_layer_state();
        app.selected_object_ids = BTreeSet::from([3]);
        app.selected_object_id = Some(3);

        app.select_objects_on_layer(2);

        assert_eq!(app.selected_object_ids, BTreeSet::from([1, 2]));
        assert_eq!(app.selected_object_id, Some(1));
    }

    #[test]
    fn select_by_type_and_similar_match_the_expected_scene_objects() {
        let box_model = PrimitiveModel::new(PrimitiveKind::Box, [10.0, 8.0, 6.0]).unwrap();
        let moved_box = box_model
            .with_transform(TransformParams {
                translation_mm: [20.0, 0.0, 0.0],
                rotation_deg: [0.0, 0.0, 45.0],
                ..TransformParams::IDENTITY
            })
            .unwrap();
        let different_box = PrimitiveModel::new(PrimitiveKind::Box, [12.0, 8.0, 6.0]).unwrap();
        let sphere = PrimitiveModel::new(PrimitiveKind::Sphere, [5.0, 0.0, 0.0]).unwrap();
        let mut app = CadApp::new();
        app.scene_layers.extend([
            SceneLayerData {
                id: 2,
                name: "Hidden".into(),
                color_rgb: [88, 172, 222],
                visible: false,
                locked: false,
            },
            SceneLayerData {
                id: 3,
                name: "Locked".into(),
                color_rgb: [191, 132, 219],
                visible: true,
                locked: true,
            },
        ]);
        app.scene_objects = vec![
            scene_item_from_model(SceneObjectData::new(1, box_model)),
            scene_item_from_model(SceneObjectData::new(2, moved_box)),
            scene_item_from_model(SceneObjectData::new(3, different_box)),
            scene_item_from_model(SceneObjectData::new(4, sphere)),
            scene_item_from_model(SceneObjectData::in_layer(5, box_model, 2)),
            scene_item_from_model(SceneObjectData::in_layer(6, box_model, 3)),
        ];
        app.sync_scene_layer_state();
        app.load_scene_item_into_editor(1);

        app.select_objects_by_type();
        assert_eq!(app.selected_object_ids, BTreeSet::from([1, 2, 3]));
        app.select_similar_objects();
        assert_eq!(app.selected_object_ids, BTreeSet::from([1, 2]));
    }

    #[test]
    fn object_visibility_persists_and_supports_undo_redo() {
        let model = PrimitiveModel::new(PrimitiveKind::Box, [10.0, 8.0, 6.0]).unwrap();
        let hidden_model = model
            .with_transform(TransformParams {
                translation_mm: [100.0, 0.0, 0.0],
                ..TransformParams::IDENTITY
            })
            .unwrap();
        let mut app = CadApp::new();
        app.scene_objects = vec![
            scene_item_from_model(SceneObjectData::new(1, hidden_model)),
            scene_item_from_model(SceneObjectData::new(2, model)),
        ];
        app.next_object_id = 3;
        app.selected_object_id = Some(1);
        app.selected_object_ids = BTreeSet::from([1]);

        app.hide_selected_scene_objects();
        assert!(!app.scene_objects[0].data.visible);
        assert!(!app.scene_objects[0].is_visible());
        assert!(!app.scene_objects[0].is_selectable());
        assert!(app.selected_object_ids.is_empty());

        let document = SceneDocument {
            next_object_id: app.next_object_id,
            next_group_id: app.next_group_id,
            objects: app.scene_objects.iter().map(|item| item.data).collect(),
            next_layer_id: app.next_scene_layer_id,
            active_layer_id: app.active_layer_id,
            layers: app.scene_layers.clone(),
        };
        let reopened = SceneDocument::parse(&document.serialize().unwrap()).unwrap();
        assert!(!reopened.objects[0].visible);
        assert!(reopened.objects[1].visible);
        assert!(reopened.layers[0].visible);

        let viewport = egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(640.0, 480.0));
        let camera = scene_camera(
            viewport,
            &app.scene_objects,
            ViewportCameraState::for_preset(ViewPreset::Isometric),
        );
        let visible_only_camera = scene_camera(
            viewport,
            &app.scene_objects[1..],
            ViewportCameraState::for_preset(ViewPreset::Isometric),
        );
        assert_eq!(
            camera.project([0.0, 0.0, 0.0]).position,
            visible_only_camera.project([0.0, 0.0, 0.0]).position
        );
        assert_eq!(
            pick_scene_object(
                &app.scene_objects,
                camera.project([100.0, 0.0, 0.0]).position,
                camera
            ),
            None
        );
        assert_eq!(
            select_scene_objects_in_rect(&app.scene_objects, camera, viewport, true),
            [2]
        );

        app.undo_scene_edit();
        assert!(app.scene_objects[0].data.visible);
        assert!(app.scene_objects[0].is_selectable());
        app.redo_scene_edit();
        assert!(!app.scene_objects[0].data.visible);
        app.show_all_hidden_scene_objects();
        assert!(app.scene_objects[0].data.visible);
        app.undo_scene_edit();
        assert!(!app.scene_objects[0].data.visible);
        app.redo_scene_edit();
        assert!(app.scene_objects[0].data.visible);
    }

    #[test]
    fn object_locks_protect_group_members_and_survive_save_undo_redo() {
        let box_model = PrimitiveModel::new(PrimitiveKind::Box, [10.0, 8.0, 6.0]).unwrap();
        let sphere_model = PrimitiveModel::new(PrimitiveKind::Sphere, [4.0, 0.0, 0.0]).unwrap();
        let mut first = SceneObjectData::new(1, box_model);
        let mut second = SceneObjectData::new(2, sphere_model);
        first.group_id = Some(1);
        second.group_id = Some(1);
        let mut app = CadApp::new();
        app.scene_objects = vec![scene_item_from_model(first), scene_item_from_model(second)];
        app.next_object_id = 3;
        app.next_group_id = 2;
        app.load_scene_item_into_editor(1);
        assert_eq!(app.selected_object_ids, BTreeSet::from([1, 2]));
        app.begin_interactive_copy();
        assert!(app.copy_session.is_some());

        app.set_scene_object_locked(1, true);
        assert!(app.copy_session.is_none());
        assert_eq!(app.interaction_mode, InteractionMode::Select);
        assert!(app.scene_objects[0].data.locked);
        assert!(!app.scene_objects[0].is_selectable());
        assert_eq!(app.selected_object_ids, BTreeSet::from([2]));
        app.delete_scene_object(1);
        assert_eq!(app.scene_objects.len(), 2);
        let locked_source = app.scene_objects[0].data;
        assert!(!app.append_scene_copies(&[locked_source], [10.0, 0.0, 0.0], true));
        assert_eq!(app.scene_objects.len(), 2);

        app.move_selected_scene_objects([6.0, 0.0, 0.0]);
        assert_eq!(
            app.scene_objects[0].data.model.transform.translation_mm,
            [0.0; 3]
        );
        assert_eq!(
            app.scene_objects[1].data.model.transform.translation_mm,
            [6.0, 0.0, 0.0]
        );

        let document = app.scene_document_for_save().unwrap();
        let reopened = SceneDocument::parse(&document.serialize().unwrap()).unwrap();
        assert!(reopened.objects[0].locked);
        assert_eq!(reopened.objects[0].group_id, Some(1));
        assert!(!reopened.objects[1].locked);
        assert_eq!(reopened.objects[1].group_id, Some(1));
        assert_eq!(
            reopened.objects[1].model.transform.translation_mm,
            [6.0, 0.0, 0.0]
        );

        app.undo_scene_edit();
        assert!(!app.scene_objects[0].data.locked);
        assert_eq!(app.selected_object_ids, BTreeSet::from([2]));
        app.load_scene_item_into_editor(2);
        assert_eq!(app.selected_object_ids, BTreeSet::from([1, 2]));
        app.redo_scene_edit();
        assert!(app.scene_objects[0].data.locked);
        assert_eq!(app.selected_object_ids, BTreeSet::from([2]));
    }

    #[test]
    fn delete_selected_objects_is_atomic_ordered_undoable_and_respects_protection() {
        let model = PrimitiveModel::new(PrimitiveKind::Box, [10.0, 8.0, 6.0]).unwrap();
        let mut objects: Vec<_> = (1..=4).map(|id| SceneObjectData::new(id, model)).collect();
        objects[1].locked = true;
        objects[2].visible = false;

        let mut app = CadApp::new();
        app.scene_objects = objects.into_iter().map(scene_item_from_model).collect();
        app.next_object_id = 5;
        app.selected_object_id = Some(1);
        app.selected_object_ids = BTreeSet::from([1, 2, 3, 4]);

        app.run_editor_command("Delete");
        assert_eq!(
            app.scene_objects
                .iter()
                .map(|item| item.data.id)
                .collect::<Vec<_>>(),
            [2, 3]
        );
        assert!(app.scene_objects[0].data.locked);
        assert!(!app.scene_objects[1].data.visible);
        assert_eq!(app.undo_stack.len(), 1);

        app.run_editor_command("Undo");
        assert_eq!(
            app.scene_objects
                .iter()
                .map(|item| item.data.id)
                .collect::<Vec<_>>(),
            [1, 2, 3, 4]
        );
        assert!(app.scene_objects[1].data.locked);
        assert!(!app.scene_objects[2].data.visible);

        app.run_editor_command("Redo");
        assert_eq!(
            app.scene_objects
                .iter()
                .map(|item| item.data.id)
                .collect::<Vec<_>>(),
            [2, 3]
        );
    }

    #[test]
    fn scene_groups_select_copy_persist_and_undo() {
        let models = [
            PrimitiveModel::new(PrimitiveKind::Box, [10.0, 8.0, 6.0]).unwrap(),
            PrimitiveModel::new(PrimitiveKind::Sphere, [4.0, 0.0, 0.0]).unwrap(),
            PrimitiveModel::new(PrimitiveKind::Cylinder, [3.0, 7.0, 0.0]).unwrap(),
        ];
        let mut app = CadApp::new();
        app.scene_objects = models
            .into_iter()
            .enumerate()
            .map(|(index, model)| {
                scene_item_from_model(SceneObjectData::new(index as u64 + 1, model))
            })
            .collect();
        app.next_object_id = 4;
        app.selected_object_id = Some(1);
        app.selected_object_ids = BTreeSet::from([1, 2]);

        app.group_selected_scene_objects();
        assert_eq!(app.scene_objects[0].data.group_id, Some(1));
        assert_eq!(app.scene_objects[1].data.group_id, Some(1));
        assert_eq!(app.scene_objects[2].data.group_id, None);
        assert_eq!(app.next_group_id, 2);

        app.clear_scene_selection();
        app.load_scene_item_into_editor(2);
        assert_eq!(app.selected_object_ids, BTreeSet::from([1, 2]));

        app.undo_scene_edit();
        assert!(app
            .scene_objects
            .iter()
            .all(|item| item.data.group_id.is_none()));
        app.redo_scene_edit();
        assert_eq!(app.scene_objects[0].data.group_id, Some(1));
        assert_eq!(app.scene_objects[1].data.group_id, Some(1));

        app.ungroup_selected_scene_objects();
        assert!(app
            .scene_objects
            .iter()
            .all(|item| item.data.group_id.is_none()));
        app.undo_scene_edit();
        assert_eq!(app.scene_objects[0].data.group_id, Some(1));
        assert_eq!(app.scene_objects[1].data.group_id, Some(1));

        let sources: Vec<_> = app
            .scene_objects
            .iter()
            .filter(|item| app.selected_object_ids.contains(&item.data.id))
            .map(|item| item.data)
            .collect();
        let (copies, next_object_id, next_group_id) = duplicate_scene_object_data(
            &sources,
            app.next_object_id,
            app.next_group_id,
            [12.0, 0.0, 0.0],
        )
        .unwrap();
        assert_eq!(copies.len(), 2);
        assert_eq!(copies[0].group_id, Some(2));
        assert_eq!(copies[1].group_id, Some(2));
        assert_eq!(next_group_id, 3);

        let document = SceneDocument {
            next_object_id,
            objects: app
                .scene_objects
                .iter()
                .map(|item| item.data)
                .chain(copies)
                .collect(),
            next_group_id,
            next_layer_id: app.next_scene_layer_id,
            active_layer_id: app.active_layer_id,
            layers: app.scene_layers.clone(),
        };
        let reopened = SceneDocument::parse(&document.serialize().unwrap()).unwrap();
        assert_eq!(reopened, document);
        assert_eq!(reopened.objects[0].group_id, Some(1));
        assert_eq!(reopened.objects[1].group_id, Some(1));
        assert_eq!(reopened.objects[3].group_id, Some(2));
        assert_eq!(reopened.objects[4].group_id, Some(2));
    }

    #[test]
    fn object_names_are_editable_undoable_and_saved_with_copies() {
        let box_model = PrimitiveModel::new(PrimitiveKind::Box, [10.0, 8.0, 6.0]).unwrap();
        let sphere_model = PrimitiveModel::new(PrimitiveKind::Sphere, [4.0, 0.0, 0.0]).unwrap();
        let mut app = CadApp::new();
        app.scene_objects = vec![
            scene_item_from_model(SceneObjectData::new(1, box_model)),
            scene_item_from_model(SceneObjectData::new(2, sphere_model)),
        ];
        app.next_object_id = 3;

        app.rename_scene_object(1, "  Center stone  ".into());
        assert_eq!(app.scene_objects[0].data.name.as_str(), "Center stone");
        app.rename_scene_object(2, "center STONE".into());
        assert_eq!(app.scene_objects[1].data.name.as_str(), "center STONE");
        app.rename_scene_object(2, "bad\nname".into());
        assert_eq!(app.scene_objects[1].data.name.as_str(), "center STONE");
        app.rename_scene_object(2, "x".repeat(65));
        assert_eq!(app.scene_objects[1].data.name.as_str(), "center STONE");

        app.undo_scene_edit();
        assert_eq!(app.scene_objects[0].data.name.as_str(), "Center stone");
        assert_eq!(app.scene_objects[1].data.name.as_str(), "Sphere 2");
        app.undo_scene_edit();
        assert_eq!(app.scene_objects[0].data.name.as_str(), "Box 1");
        app.redo_scene_edit();
        assert_eq!(app.scene_objects[0].data.name.as_str(), "Center stone");
        app.redo_scene_edit();
        assert_eq!(app.scene_objects[1].data.name.as_str(), "center STONE");

        let (copies, next_id, next_group_id) = duplicate_scene_object_data(
            &[app.scene_objects[0].data],
            app.next_object_id,
            app.next_group_id,
            [5.0, 0.0, 0.0],
        )
        .unwrap();
        assert_eq!(copies[0].name.as_str(), "Center stone Copy 3");
        let document = SceneDocument {
            next_object_id: next_id,
            next_group_id,
            objects: app
                .scene_objects
                .iter()
                .map(|item| item.data)
                .chain(copies)
                .collect(),
            next_layer_id: app.next_scene_layer_id,
            active_layer_id: app.active_layer_id,
            layers: app.scene_layers.clone(),
        };
        let reopened = SceneDocument::parse(&document.serialize().unwrap()).unwrap();
        assert_eq!(reopened.objects[0].name.as_str(), "Center stone");
        assert_eq!(reopened.objects[2].name.as_str(), "Center stone Copy 3");
    }

    #[test]
    fn layer_names_can_be_edited_and_invalid_names_are_rejected() {
        let mut app = CadApp::new();
        app.scene_layers.push(SceneLayerData {
            id: 2,
            name: "Layer 02".into(),
            color_rgb: [88, 172, 222],
            visible: true,
            locked: false,
        });

        app.rename_scene_layer(2, "  Gemstones  ".into());
        assert_eq!(app.scene_layers[1].name, "Gemstones");
        app.rename_scene_layer(2, "Default".into());
        assert_eq!(app.scene_layers[1].name, "Gemstones");
        app.rename_scene_layer(2, "   ".into());
        assert_eq!(app.scene_layers[1].name, "Gemstones");
        app.rename_scene_layer(2, format!("{}x", "a".repeat(64)));
        assert_eq!(app.scene_layers[1].name, "Gemstones");
    }

    #[test]
    fn only_empty_non_default_layers_can_be_deleted() {
        let mut app = CadApp::new();
        app.scene_layers.extend([
            SceneLayerData {
                id: 2,
                name: "Empty".into(),
                color_rgb: [88, 172, 222],
                visible: true,
                locked: false,
            },
            SceneLayerData {
                id: 3,
                name: "In use".into(),
                color_rgb: [191, 132, 219],
                visible: true,
                locked: false,
            },
        ]);
        let model = PrimitiveModel::new(PrimitiveKind::Box, [10.0, 8.0, 6.0]).unwrap();
        app.scene_objects = vec![scene_item_from_model(SceneObjectData::in_layer(
            1, model, 3,
        ))];
        app.active_layer_id = 2;

        app.delete_empty_scene_layer(2);
        assert!(app.scene_layers.iter().all(|layer| layer.id != 2));
        assert_eq!(app.active_layer_id, DEFAULT_SCENE_LAYER_ID);
        app.delete_empty_scene_layer(3);
        app.delete_empty_scene_layer(DEFAULT_SCENE_LAYER_ID);
        assert!(app.scene_layers.iter().any(|layer| layer.id == 3));
        assert!(app
            .scene_layers
            .iter()
            .any(|layer| layer.id == DEFAULT_SCENE_LAYER_ID));
    }

    #[test]
    fn deleting_a_layer_preserves_earlier_object_undo_history() {
        let mut app = CadApp::new();
        app.scene_layers.push(SceneLayerData {
            id: 2,
            name: "Parts".into(),
            color_rgb: [88, 172, 222],
            visible: true,
            locked: false,
        });
        app.active_layer_id = 2;
        let model = PrimitiveModel::new(PrimitiveKind::Box, [10.0, 8.0, 6.0]).unwrap();
        let id = app.add_scene_model(model).unwrap();
        app.delete_scene_object(id);
        app.delete_empty_scene_layer(2);
        assert!(app.scene_layers.iter().all(|layer| layer.id != 2));

        app.undo_scene_edit();
        assert!(app.scene_layers.iter().any(|layer| layer.id == 2));
        app.undo_scene_edit();
        assert_eq!(app.scene_objects[0].data.layer_id, 2);

        app.redo_scene_edit();
        assert!(app.scene_objects.is_empty());
        app.redo_scene_edit();
        assert!(app.scene_layers.iter().all(|layer| layer.id != 2));
    }

    #[test]
    fn locked_and_hidden_layers_block_viewport_edits() {
        let model = PrimitiveModel::new(PrimitiveKind::Box, [10.0, 8.0, 6.0]).unwrap();
        let mut app = CadApp::new();
        app.scene_layers.push(SceneLayerData {
            id: 2,
            name: "Reference".into(),
            color_rgb: [88, 172, 222],
            visible: true,
            locked: true,
        });
        app.next_scene_layer_id = 3;
        app.active_layer_id = 2;
        app.scene_objects = vec![scene_item_from_model(SceneObjectData::in_layer(
            1, model, 2,
        ))];
        app.sync_scene_layer_state();
        app.selected_object_id = Some(1);
        app.selected_object_ids = BTreeSet::from([1]);

        app.move_selected_scene_objects([5.0, 0.0, 0.0]);
        app.delete_scene_object(1);
        assert!(app
            .transform_selected_scene_objects([0.0, 0.0, 45.0], 1.0)
            .is_err());
        assert_eq!(app.scene_objects.len(), 1);
        assert_eq!(
            app.scene_objects[0].data.model.transform.translation_mm,
            [0.0; 3]
        );
        assert!(app.add_scene_model(model).is_err());

        app.toggle_scene_layer_visibility(2);
        assert!(!app.scene_objects[0].layer_visible);
        assert!(app.selected_object_ids.is_empty());
        let rect = egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(640.0, 480.0));
        let camera = scene_camera(
            rect,
            &app.scene_objects,
            ViewportCameraState::for_preset(ViewPreset::Isometric),
        );
        assert_eq!(
            pick_scene_object(&app.scene_objects, rect.center(), camera),
            None
        );
        assert!(select_scene_objects_in_rect(&app.scene_objects, camera, rect, true).is_empty());
    }

    #[test]
    fn copy_duplicates_a_group_as_one_undoable_persistent_scene_edit() {
        let mirrored = PrimitiveModel::new(PrimitiveKind::Box, [8.0, 6.0, 2.0])
            .unwrap()
            .with_transform(TransformParams {
                translation_mm: [1.0, 2.0, 3.0],
                mirror_axes: [true, false, false],
                ..TransformParams::IDENTITY
            })
            .unwrap();
        let sphere = PrimitiveModel::new(PrimitiveKind::Sphere, [3.0, 0.0, 0.0])
            .unwrap()
            .with_transform(TransformParams {
                translation_mm: [10.0, 0.0, 0.0],
                ..TransformParams::IDENTITY
            })
            .unwrap();
        let mut app = CadApp::new();
        app.scene_objects = vec![
            scene_item_from_model(SceneObjectData {
                layer_id: DEFAULT_SCENE_LAYER_ID,
                visible: true,
                locked: false,
                name: SceneObjectName::new("Test object").unwrap(),
                group_id: None,
                id: 1,
                model: mirrored,
            }),
            scene_item_from_model(SceneObjectData {
                layer_id: DEFAULT_SCENE_LAYER_ID,
                visible: true,
                locked: false,
                name: SceneObjectName::new("Test object").unwrap(),
                group_id: None,
                id: 2,
                model: sphere,
            }),
        ];
        app.next_object_id = 3;
        app.selected_object_id = Some(1);
        app.selected_object_ids = BTreeSet::from([1, 2]);

        app.run_editor_command("Copy 2 -1 0.5");
        assert_eq!(app.scene_objects.len(), 4);
        assert_eq!(app.undo_stack.len(), 1);
        assert_eq!(app.selected_object_ids, BTreeSet::from([3, 4]));
        assert_eq!(app.scene_objects[2].data.id, 3);
        assert_eq!(app.scene_objects[2].data.model.kind, mirrored.kind);
        assert_eq!(app.scene_objects[2].data.model.values(), mirrored.values());
        assert_eq!(
            app.scene_objects[2].data.model.transform.translation_mm,
            [-1.0, 1.0, 3.5]
        );
        assert_eq!(
            app.scene_objects[3].data.model.transform.translation_mm,
            [12.0, -1.0, 0.5]
        );

        app.undo_scene_edit();
        assert_eq!(
            app.scene_objects
                .iter()
                .map(|item| item.data.id)
                .collect::<Vec<_>>(),
            [1, 2]
        );
        app.redo_scene_edit();
        assert_eq!(
            app.scene_objects
                .iter()
                .map(|item| item.data.id)
                .collect::<Vec<_>>(),
            [1, 2, 3, 4]
        );

        let document = SceneDocument {
            next_layer_id: DEFAULT_SCENE_LAYER_ID + 1,
            active_layer_id: DEFAULT_SCENE_LAYER_ID,
            layers: vec![SceneLayerData::default_layer()],
            next_object_id: app.next_object_id,
            next_group_id: app.next_group_id,
            objects: app.scene_objects.iter().map(|item| item.data).collect(),
        };
        assert_eq!(
            SceneDocument::parse(&document.serialize().unwrap()).unwrap(),
            document
        );
    }

    #[test]
    fn interactive_copy_uses_base_and_repeat_targets_with_live_preview_and_undo() {
        let mirrored = PrimitiveModel::new(PrimitiveKind::Box, [8.0, 6.0, 2.0])
            .unwrap()
            .with_transform(TransformParams {
                translation_mm: [1.0, 2.0, 3.0],
                mirror_axes: [true, false, false],
                ..TransformParams::IDENTITY
            })
            .unwrap();
        let sphere = PrimitiveModel::new(PrimitiveKind::Sphere, [3.0, 0.0, 0.0])
            .unwrap()
            .with_transform(TransformParams {
                translation_mm: [10.0, 0.0, 0.0],
                ..TransformParams::IDENTITY
            })
            .unwrap();
        let mut app = CadApp::new();
        app.scene_objects = vec![
            scene_item_from_model(SceneObjectData {
                layer_id: DEFAULT_SCENE_LAYER_ID,
                visible: true,
                locked: false,
                name: SceneObjectName::new("Test object").unwrap(),
                group_id: None,
                id: 1,
                model: mirrored,
            }),
            scene_item_from_model(SceneObjectData {
                layer_id: DEFAULT_SCENE_LAYER_ID,
                visible: true,
                locked: false,
                name: SceneObjectName::new("Test object").unwrap(),
                group_id: None,
                id: 2,
                model: sphere,
            }),
        ];
        app.next_object_id = 3;
        app.selected_object_id = Some(1);
        app.selected_object_ids = BTreeSet::from([1, 2]);

        app.run_editor_command("Copy");
        assert_eq!(app.interaction_mode, InteractionMode::Copy);
        assert_eq!(app.scene_objects.len(), 2);
        app.handle_copy_viewport_click([0.0, 0.0, 0.0]);
        assert_eq!(app.scene_objects.len(), 2);

        let preview = app.copy_viewport_preview(Some(SnappedPoint {
            position_mm: [3.0, -1.0, 2.0],
            kind: SnapKind::Grid,
        }));
        assert_eq!(preview.objects.len(), 2);
        assert_eq!(preview.base_point_mm, Some([0.0, 0.0, 0.0]));
        assert_eq!(preview.target_point_mm, Some([3.0, -1.0, 2.0]));
        assert_eq!(
            preview.objects[0].data.model.transform.translation_mm,
            [-2.0, 1.0, 5.0]
        );
        assert_eq!(
            app.scene_objects.len(),
            2,
            "preview leaves the source scene untouched"
        );

        app.handle_copy_viewport_click([3.0, -1.0, 2.0]);
        app.handle_copy_viewport_click([1.0, 2.0, 3.0]);
        assert_eq!(app.scene_objects.len(), 6);
        assert_eq!(
            app.undo_stack.len(),
            2,
            "each target is one undoable placement"
        );
        assert_eq!(app.selected_object_ids, BTreeSet::from([1, 2]));
        assert_eq!(
            app.scene_objects[2].data.model.transform.translation_mm,
            [-2.0, 1.0, 5.0]
        );
        assert_eq!(
            app.scene_objects[3].data.model.transform.translation_mm,
            [13.0, -1.0, 2.0]
        );
        assert_eq!(
            app.scene_objects[4].data.model.transform.translation_mm,
            [0.0, 4.0, 6.0]
        );
        assert_eq!(
            app.scene_objects[5].data.model.transform.translation_mm,
            [11.0, 2.0, 3.0]
        );
        assert_eq!(app.interaction_mode, InteractionMode::Copy);

        app.undo_scene_edit();
        assert_eq!(app.scene_objects.len(), 4);
        app.redo_scene_edit();
        assert_eq!(app.scene_objects.len(), 6);

        let document = SceneDocument {
            next_layer_id: DEFAULT_SCENE_LAYER_ID + 1,
            active_layer_id: DEFAULT_SCENE_LAYER_ID,
            layers: vec![SceneLayerData::default_layer()],
            next_object_id: app.next_object_id,
            next_group_id: app.next_group_id,
            objects: app.scene_objects.iter().map(|item| item.data).collect(),
        };
        assert_eq!(
            SceneDocument::parse(&document.serialize().unwrap()).unwrap(),
            document
        );
        app.finish_interactive_copy();
        assert_eq!(app.interaction_mode, InteractionMode::Select);
        assert_eq!(app.selected_object_ids, BTreeSet::from([1, 2]));
    }

    #[test]
    fn placement_preview_follows_cursor_without_changing_tool_parameters() {
        let model = PrimitiveModel::new(PrimitiveKind::Box, [10.0, 8.0, 6.0])
            .unwrap()
            .with_transform(TransformParams {
                translation_mm: [2.0, -1.0, 3.0],
                ..TransformParams::IDENTITY
            })
            .unwrap();

        let preview = placement_preview_item(model, [10.0, 20.0, 30.0]).unwrap();

        assert_eq!(model.transform.translation_mm, [2.0, -1.0, 3.0]);
        assert_eq!(
            preview.data.model.transform.translation_mm,
            [12.0, 19.0, 33.0]
        );
        assert!(!preview.mesh.faces.is_empty());
    }

    #[test]
    fn viewport_line_drafts_map_to_each_construction_plane() {
        let kernel = openjewelcad_cad_ffi::Kernel::from_environment().unwrap();
        for preset in [
            ViewPreset::Top,
            ViewPreset::Front,
            ViewPreset::Right,
            ViewPreset::Custom,
        ] {
            let mut view = ViewportCameraState::for_preset(preset);
            if preset == ViewPreset::Custom {
                view.yaw = 0.73;
                view.elevation = 0.37;
            }
            let camera = scene_camera(
                egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0)),
                &[],
                view,
            );
            let (plane_right, plane_up) = camera.construction_plane_basis();
            let start = camera.construction_plane_point([2.0, -3.0]).map(f64::from);
            let end = camera.construction_plane_point([8.0, 4.0]).map(f64::from);
            let draft = CurveDraft {
                kind: PrimitiveKind::LineCurve,
                drawing_mode: CurveDrawingMode::Points,
                view_index: 0,
                plane_right,
                plane_up,
                points_mm: vec![start, end],
            };

            let model = curve_model_from_draft(&draft).unwrap();
            let line = model.line.unwrap();
            assert_eq!(line.start_mm, [0.0, 0.0]);
            assert!((line.end_mm[0] - 6.0).abs() < 1e-5);
            assert!((line.end_mm[1] - 7.0).abs() < 1e-5);
            let rotation = rotation_matrix_from_euler(model.transform.rotation_deg);
            let endpoint_local = [line.end_mm[0], line.end_mm[1], 0.0];
            let endpoint_rotated = apply_rotation_matrix(rotation, endpoint_local);
            let endpoint_world: [f64; 3] = std::array::from_fn(|axis| {
                model.transform.translation_mm[axis] + endpoint_rotated[axis]
            });
            assert!(
                endpoint_world
                    .iter()
                    .zip(end)
                    .all(|(actual, expected)| (actual - expected).abs() < 1e-5),
                "line was not reconstructed on the {preset:?} construction plane"
            );
            let shape = model.create_shape(&kernel).unwrap();
            assert!(shape.is_valid().unwrap());
            assert!((shape.length_mm().unwrap() - 85.0_f64.sqrt()).abs() < 1e-4);

            let rectangle = CurveDraft {
                kind: PrimitiveKind::PolylineCurve,
                drawing_mode: CurveDrawingMode::Rectangle,
                view_index: 0,
                plane_right,
                plane_up,
                points_mm: vec![
                    start,
                    camera.construction_plane_point([8.0, 4.0]).map(f64::from),
                ],
            };
            assert!(rectangle.can_finish());
            let rectangle_model = curve_model_from_draft(&rectangle).unwrap();
            assert_eq!(rectangle_model.profile.points().len(), 4);
            assert!(rectangle_model
                .profile
                .points()
                .iter()
                .zip([[0.0, 0.0], [6.0, 0.0], [6.0, 7.0], [0.0, 7.0]])
                .all(|(actual, expected)| (actual[0] - expected[0]).abs() < 1e-5
                    && (actual[1] - expected[1]).abs() < 1e-5));
            let rectangle_shape = rectangle_model.create_shape(&kernel).unwrap();
            assert!(rectangle_shape.is_valid().unwrap());
            assert!((rectangle_shape.length_mm().unwrap() - 26.0).abs() < 1e-4);

            let circle = CurveDraft {
                kind: PrimitiveKind::CircleCurve,
                drawing_mode: CurveDrawingMode::Points,
                view_index: 0,
                plane_right,
                plane_up,
                points_mm: vec![start, end],
            };
            assert!(circle.can_finish());
            let circle_model = curve_model_from_draft(&circle).unwrap();
            assert!((circle_model.values()[0] - 85.0_f64.sqrt()).abs() < 1e-5);
            let circle_shape = circle_model.create_shape(&kernel).unwrap();
            assert!(circle_shape.is_valid().unwrap());
            assert!(
                (circle_shape.length_mm().unwrap() - std::f64::consts::TAU * 85.0_f64.sqrt()).abs()
                    < 1e-3
            );

            let ellipse = CurveDraft {
                kind: PrimitiveKind::EllipseCurve,
                drawing_mode: CurveDrawingMode::Points,
                view_index: 0,
                plane_right,
                plane_up,
                points_mm: vec![
                    start,
                    camera.construction_plane_point([8.0, -3.0]).map(f64::from),
                    camera.construction_plane_point([2.0, -1.0]).map(f64::from),
                ],
            };
            assert!(ellipse.can_finish());
            let ellipse_model = curve_model_from_draft(&ellipse).unwrap();
            let ellipse_values = ellipse_model.values();
            assert!((ellipse_values[0] - 6.0).abs() < 1e-5);
            assert!((ellipse_values[1] - 2.0).abs() < 1e-5);
            let ellipse_shape = ellipse_model.create_shape(&kernel).unwrap();
            assert!(ellipse_shape.is_valid().unwrap());

            let arc = CurveDraft {
                kind: PrimitiveKind::ArcCurve,
                drawing_mode: CurveDrawingMode::Points,
                view_index: 0,
                plane_right,
                plane_up,
                points_mm: vec![
                    start,
                    camera.construction_plane_point([7.0, -3.0]).map(f64::from),
                    camera.construction_plane_point([2.0, 2.0]).map(f64::from),
                ],
            };
            assert!(arc.can_finish());
            let arc_model = curve_model_from_draft(&arc).unwrap();
            assert!((arc_model.values()[0] - 5.0).abs() < 1e-5);
            assert!((arc_model.arc.unwrap().sweep_angle_deg - 90.0).abs() < 1e-5);
            let arc_shape = arc_model.create_shape(&kernel).unwrap();
            assert!(arc_shape.is_valid().unwrap());
            assert!((arc_shape.length_mm().unwrap() - 2.5 * std::f64::consts::PI).abs() < 1e-3);
        }
    }

    #[test]
    fn viewport_clicks_create_editable_line_and_polyline_scene_objects() {
        let camera = scene_camera(
            egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0)),
            &[],
            ViewportCameraState::for_preset(ViewPreset::Top),
        );
        let mut app = CadApp::new();
        app.kind = PrimitiveKind::LineCurve;
        app.interaction_mode = InteractionMode::Place;
        app.handle_tool_viewport_click([1.0, 2.0, 0.0], camera, 0);
        assert!(app.scene_objects.is_empty());
        assert_eq!(app.curve_draft.as_ref().unwrap().points_mm.len(), 1);
        app.handle_tool_viewport_click([4.0, 6.0, 0.0], camera, 0);
        assert_eq!(app.scene_objects.len(), 1);
        let line = app.scene_objects[0].data.model;
        assert_eq!(line.kind, PrimitiveKind::LineCurve);
        assert_eq!(line.transform.translation_mm, [1.0, 2.0, 0.0]);
        assert_eq!(line.line.unwrap().start_mm, [0.0, 0.0]);
        assert_eq!(line.line.unwrap().end_mm, [3.0, 4.0]);
        assert!(app.curve_draft.is_none());

        app.undo_scene_edit();
        assert!(app.scene_objects.is_empty());
        app.redo_scene_edit();
        assert_eq!(app.scene_objects.len(), 1);

        app.kind = PrimitiveKind::OpenPolylineCurve;
        app.interaction_mode = InteractionMode::Place;
        app.handle_tool_viewport_click([0.0, 0.0, 0.0], camera, 0);
        app.handle_tool_viewport_click([5.0, 0.0, 0.0], camera, 0);
        app.handle_tool_viewport_click([5.0, 5.0, 0.0], camera, 0);
        app.finish_curve_draft();
        assert_eq!(app.scene_objects.len(), 2);
        let polyline = app.scene_objects[1].data.model;
        assert_eq!(polyline.kind, PrimitiveKind::OpenPolylineCurve);
        assert_eq!(
            polyline.open_polyline.unwrap().points(),
            &[[0.0, 0.0], [5.0, 0.0], [5.0, 5.0]]
        );
        assert!(app.curve_draft.is_none());
        let kernel = openjewelcad_cad_ffi::Kernel::from_environment().unwrap();
        let shape = polyline.create_shape(&kernel).unwrap();
        assert!(shape.is_valid().unwrap());
        assert!((shape.length_mm().unwrap() - 10.0).abs() < 1e-4);

        app.kind = PrimitiveKind::PolylineCurve;
        app.interaction_mode = InteractionMode::Place;
        app.handle_tool_viewport_click([0.0, 0.0, 0.0], camera, 0);
        app.handle_tool_viewport_click([6.0, 0.0, 0.0], camera, 0);
        app.handle_tool_viewport_click([0.0, 8.0, 0.0], camera, 0);
        app.finish_curve_draft();
        assert_eq!(app.scene_objects.len(), 3);
        let closed = app.scene_objects[2].data.model;
        assert_eq!(closed.kind, PrimitiveKind::PolylineCurve);
        let shape = closed.create_shape(&kernel).unwrap();
        assert!(shape.is_valid().unwrap());
        assert!((shape.length_mm().unwrap() - 24.0).abs() < 1e-4);

        let document = SceneDocument {
            next_layer_id: DEFAULT_SCENE_LAYER_ID + 1,
            active_layer_id: DEFAULT_SCENE_LAYER_ID,
            layers: vec![SceneLayerData::default_layer()],
            next_object_id: app.next_object_id,
            next_group_id: app.next_group_id,
            objects: app.scene_objects.iter().map(|item| item.data).collect(),
        };
        assert_eq!(
            SceneDocument::parse(&document.serialize().unwrap()).unwrap(),
            document
        );
    }

    #[test]
    fn viewport_circle_and_ellipse_tools_create_snapped_parametric_curves() {
        let camera = scene_camera(
            egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0)),
            &[],
            ViewportCameraState::for_preset(ViewPreset::Top),
        );
        let mut app = CadApp::new();
        let existing = PrimitiveModel::new(PrimitiveKind::Box, [2.0, 2.0, 2.0]).unwrap();
        app.add_scene_model(existing).unwrap();

        app.kind = PrimitiveKind::CircleCurve;
        app.interaction_mode = InteractionMode::Place;
        app.handle_tool_viewport_click([2.0, 3.0, 0.0], camera, 0);
        assert_eq!(app.scene_objects.len(), 1);
        assert!(app.curve_draft.is_some());
        app.handle_tool_viewport_click([7.0, 3.0, 0.0], camera, 0);
        assert_eq!(app.scene_objects.len(), 2);
        assert!(app.curve_draft.is_none());
        let circle = app.scene_objects[1].data.model;
        assert_eq!(circle.kind, PrimitiveKind::CircleCurve);
        assert_eq!(circle.values(), [5.0, 0.0, 0.0]);
        assert_eq!(circle.transform.translation_mm, [2.0, 3.0, 0.0]);

        app.kind = PrimitiveKind::EllipseCurve;
        app.interaction_mode = InteractionMode::Place;
        app.handle_tool_viewport_click([10.0, 10.0, 0.0], camera, 0);
        app.handle_tool_viewport_click([16.0, 10.0, 0.0], camera, 0);
        assert!(app.curve_draft.is_some());
        app.handle_tool_viewport_click([10.0, 12.0, 0.0], camera, 0);
        assert_eq!(app.scene_objects.len(), 3);
        assert!(app.curve_draft.is_none());
        let ellipse = app.scene_objects[2].data.model;
        assert_eq!(ellipse.kind, PrimitiveKind::EllipseCurve);
        assert_eq!(ellipse.values(), [6.0, 2.0, 0.0]);
        assert_eq!(ellipse.transform.translation_mm, [10.0, 10.0, 0.0]);

        let document = SceneDocument {
            next_layer_id: DEFAULT_SCENE_LAYER_ID + 1,
            active_layer_id: DEFAULT_SCENE_LAYER_ID,
            layers: vec![SceneLayerData::default_layer()],
            next_object_id: app.next_object_id,
            next_group_id: app.next_group_id,
            objects: app.scene_objects.iter().map(|item| item.data).collect(),
        };
        assert_eq!(
            SceneDocument::parse(&document.serialize().unwrap()).unwrap(),
            document
        );
    }

    #[test]
    fn rectangle_command_draws_multiple_profiles_without_replacing_the_scene() {
        let camera = scene_camera(
            egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0)),
            &[],
            ViewportCameraState::for_preset(ViewPreset::Top),
        );
        let mut app = CadApp::new();
        app.add_scene_model(PrimitiveModel::new(PrimitiveKind::Box, [2.0, 2.0, 2.0]).unwrap())
            .unwrap();
        app.run_editor_command("Rectangle");
        assert_eq!(app.kind, PrimitiveKind::PolylineCurve);
        assert_eq!(app.curve_drawing_mode, CurveDrawingMode::Rectangle);

        app.handle_tool_viewport_click([10.0, 8.0, 0.0], camera, 0);
        let draft = app.curve_draft.as_ref().unwrap();
        assert_eq!(draft.points_mm.len(), 1);
        assert_eq!(draft.drawing_mode, CurveDrawingMode::Rectangle);
        let preview = curve_draft_preview_points(
            draft,
            Some(SnappedPoint {
                position_mm: [4.0, 3.0, 0.0],
                kind: SnapKind::Grid,
            }),
        );
        assert_eq!(preview.len(), 5);
        assert_eq!(preview[0], [10.0, 8.0, 0.0]);
        assert_eq!(preview[1], [4.0, 8.0, 0.0]);
        assert_eq!(preview[2], [4.0, 3.0, 0.0]);

        app.handle_tool_viewport_click([4.0, 3.0, 0.0], camera, 0);
        assert_eq!(app.scene_objects.len(), 2);
        assert!(app.curve_draft.is_none());
        let rectangle = app.scene_objects[1].data.model;
        assert_eq!(rectangle.kind, PrimitiveKind::PolylineCurve);
        assert_eq!(rectangle.transform.translation_mm, [10.0, 8.0, 0.0]);
        assert_eq!(rectangle.profile.points().len(), 4);
        assert_eq!(app.curve_drawing_mode, CurveDrawingMode::Rectangle);

        app.handle_tool_viewport_click([20.0, 20.0, 0.0], camera, 0);
        app.handle_tool_viewport_click([25.0, 26.0, 0.0], camera, 0);
        assert_eq!(app.scene_objects.len(), 3);

        let document = SceneDocument {
            next_layer_id: DEFAULT_SCENE_LAYER_ID + 1,
            active_layer_id: DEFAULT_SCENE_LAYER_ID,
            layers: vec![SceneLayerData::default_layer()],
            next_object_id: app.next_object_id,
            next_group_id: app.next_group_id,
            objects: app.scene_objects.iter().map(|item| item.data).collect(),
        };
        assert_eq!(
            SceneDocument::parse(&document.serialize().unwrap()).unwrap(),
            document
        );
    }

    #[test]
    fn rectangle_draft_rejects_zero_width_or_height() {
        let draft = CurveDraft {
            kind: PrimitiveKind::PolylineCurve,
            drawing_mode: CurveDrawingMode::Rectangle,
            view_index: 0,
            plane_right: [1.0, 0.0, 0.0],
            plane_up: [0.0, 1.0, 0.0],
            points_mm: vec![[0.0, 0.0, 0.0], [5.0, 0.0, 0.0]],
        };
        assert!(!draft.can_finish());
        assert!(curve_model_from_draft(&draft).is_err());
    }

    #[test]
    fn rectangle_preview_uses_active_view_plane_and_two_corners() {
        let draft = CurveDraft {
            kind: PrimitiveKind::PolylineCurve,
            drawing_mode: CurveDrawingMode::Rectangle,
            view_index: 0,
            plane_right: [1.0, 0.0, 0.0],
            plane_up: [0.0, 0.0, 1.0],
            points_mm: vec![[1.0, 2.0, 3.0]],
        };
        let preview = curve_draft_preview_points(
            &draft,
            Some(SnappedPoint {
                position_mm: [4.0, 2.0, 8.0],
                kind: SnapKind::None,
            }),
        );
        assert_eq!(
            preview,
            vec![
                [1.0, 2.0, 3.0],
                [4.0, 2.0, 3.0],
                [4.0, 2.0, 8.0],
                [1.0, 2.0, 8.0],
                [1.0, 2.0, 3.0],
            ]
        );
    }

    #[test]
    fn arc_command_draws_and_saves_a_counter_clockwise_curve() {
        let camera = scene_camera(
            egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0)),
            &[],
            ViewportCameraState::for_preset(ViewPreset::Top),
        );
        let mut app = CadApp::new();
        app.add_scene_model(PrimitiveModel::new(PrimitiveKind::Box, [2.0, 2.0, 2.0]).unwrap())
            .unwrap();
        app.run_editor_command("Arc");
        assert_eq!(app.kind, PrimitiveKind::ArcCurve);
        app.handle_tool_viewport_click([10.0, 20.0, 0.0], camera, 0);
        app.handle_tool_viewport_click([15.0, 20.0, 0.0], camera, 0);
        assert_eq!(app.scene_objects.len(), 1);
        assert_eq!(app.curve_draft.as_ref().unwrap().points_mm.len(), 2);
        assert_eq!(
            curve_draft_points_with_hover(
                app.curve_draft.as_ref().unwrap(),
                Some(SnappedPoint {
                    position_mm: [10.0, 25.0, 0.0],
                    kind: SnapKind::Grid,
                }),
            )
            .len(),
            3
        );
        let live_preview = curve_draft_preview_points(
            app.curve_draft.as_ref().unwrap(),
            Some(SnappedPoint {
                position_mm: [10.0, 25.0, 0.0],
                kind: SnapKind::Grid,
            }),
        );
        assert!(live_preview.len() >= 20);
        assert!((live_preview[0][0] - 15.0).abs() < 1e-8);
        assert!((live_preview.last().unwrap()[1] - 25.0).abs() < 1e-8);

        app.handle_tool_viewport_click([10.0, 25.0, 0.0], camera, 0);
        assert_eq!(app.scene_objects.len(), 2);
        assert!(app.curve_draft.is_none());
        let arc = app.scene_objects[1].data.model;
        assert_eq!(arc.kind, PrimitiveKind::ArcCurve);
        assert_eq!(arc.values(), [5.0, 0.0, 0.0]);
        assert!((arc.arc.unwrap().start_angle_deg).abs() < 1e-8);
        assert!((arc.arc.unwrap().sweep_angle_deg - 90.0).abs() < 1e-8);
        assert_eq!(arc.transform.translation_mm, [10.0, 20.0, 0.0]);

        let document = SceneDocument {
            next_layer_id: DEFAULT_SCENE_LAYER_ID + 1,
            active_layer_id: DEFAULT_SCENE_LAYER_ID,
            layers: vec![SceneLayerData::default_layer()],
            next_object_id: app.next_object_id,
            next_group_id: app.next_group_id,
            objects: app.scene_objects.iter().map(|item| item.data).collect(),
        };
        assert_eq!(
            SceneDocument::parse(&document.serialize().unwrap()).unwrap(),
            document
        );
    }

    #[test]
    fn arc_draft_rejects_a_full_circle_as_an_open_arc() {
        let draft = CurveDraft {
            kind: PrimitiveKind::ArcCurve,
            drawing_mode: CurveDrawingMode::Points,
            view_index: 0,
            plane_right: [1.0, 0.0, 0.0],
            plane_up: [0.0, 1.0, 0.0],
            points_mm: vec![[0.0, 0.0, 0.0], [5.0, 0.0, 0.0], [10.0, 0.0, 0.0]],
        };
        assert!(!draft.can_finish());
        assert!(curve_model_from_draft(&draft).is_err());
    }

    #[test]
    fn ellipse_viewport_preview_uses_a_perpendicular_minor_axis() {
        let draft = CurveDraft {
            kind: PrimitiveKind::EllipseCurve,
            drawing_mode: CurveDrawingMode::Points,
            view_index: 0,
            plane_right: [1.0, 0.0, 0.0],
            plane_up: [0.0, 0.0, 1.0],
            points_mm: vec![[1.0, 2.0, 3.0], [7.0, 2.0, 3.0]],
        };
        let hover = SnappedPoint {
            position_mm: [1.0, 2.0, 5.0],
            kind: SnapKind::None,
        };

        let preview = curve_draft_preview_points(&draft, Some(hover));

        assert_eq!(preview.len(), 65);
        assert!((preview[0][0] - 7.0).abs() < 1e-8);
        assert!((preview[0][2] - 3.0).abs() < 1e-8);
        assert!((preview[16][0] - 1.0).abs() < 1e-8);
        assert!((preview[16][2] - 5.0).abs() < 1e-8);
    }

    #[test]
    fn circle_viewport_preview_tracks_the_snapped_radius() {
        let draft = CurveDraft {
            kind: PrimitiveKind::CircleCurve,
            drawing_mode: CurveDrawingMode::Points,
            view_index: 0,
            plane_right: [1.0, 0.0, 0.0],
            plane_up: [0.0, 0.0, 1.0],
            points_mm: vec![[2.0, 3.0, 4.0]],
        };
        let hover = SnappedPoint {
            position_mm: [5.0, 3.0, 4.0],
            kind: SnapKind::Grid,
        };

        let preview = curve_draft_preview_points(&draft, Some(hover));

        assert_eq!(preview.len(), 65);
        assert!((preview[0][0] - 5.0).abs() < 1e-8);
        assert!((preview[0][2] - 4.0).abs() < 1e-8);
        assert!((preview[16][0] - 2.0).abs() < 1e-8);
        assert!((preview[16][2] - 7.0).abs() < 1e-8);
    }

    #[test]
    fn ellipse_draft_rejects_a_zero_minor_axis() {
        let draft = CurveDraft {
            kind: PrimitiveKind::EllipseCurve,
            drawing_mode: CurveDrawingMode::Points,
            view_index: 0,
            plane_right: [1.0, 0.0, 0.0],
            plane_up: [0.0, 1.0, 0.0],
            points_mm: vec![[0.0, 0.0, 0.0], [5.0, 0.0, 0.0], [8.0, 0.0, 0.0]],
        };

        assert!(!draft.can_finish());
        assert!(curve_model_from_draft(&draft).is_err());
    }

    #[test]
    fn angled_closed_profile_preview_tracks_direction_and_stays_fitted() {
        let profile = circle_profile(2.0);
        let direction = [0.0, 3.0, 4.0];
        let mesh = polygon_prism_preview_mesh(profile, 5.0, direction);
        assert_eq!(mesh.vertices.len(), 128);
        assert!(mesh.faces.len() > 64);
        for vertex in &mesh.vertices {
            assert!(vertex.iter().all(|coordinate| coordinate.is_finite()));
            assert!(vertex
                .iter()
                .all(|coordinate| coordinate.abs() <= 1.0 + 1e-6));
        }

        let extent = vector_extrusion_preview_extent(profile, 5.0, direction);
        let first_top_vertex = mesh.vertices[64];
        for (actual, expected) in first_top_vertex.into_iter().zip([0.4, 0.6, 0.8]) {
            assert!((f64::from(actual) - expected).abs() < 1e-6);
        }
        assert!((extent - 5.0).abs() < 1e-9);
        assert!(mesh
            .faces
            .iter()
            .flat_map(|face| &face.indices)
            .all(|index| *index < mesh.vertices.len()));
    }

    #[test]
    fn bezier_preview_is_smooth_and_extruded_surface_stays_inside_viewport() {
        let controls = OpenPolylineFeature::bezier_default();
        let samples = sampled_bezier_points(controls.points(), 48);
        assert_eq!(samples.len(), 49);
        assert_eq!(samples[0], controls.points()[0]);
        assert_eq!(samples[48], controls.points()[3]);
        assert!(samples[12][1] > 1.0);
        assert!(samples[36][1] < -1.0);

        let direction = [0.0, 3.0, 4.0];
        let extent = preview_model_extent(
            PrimitiveKind::BezierSurface,
            [5.0, 0.0, 0.0],
            PolygonProfile::default(),
            LineFeature::default(),
            controls,
            direction,
        );
        assert!((extent - 9.0).abs() < 1e-9);
        let mesh = make_preview_mesh(
            PrimitiveKind::BezierSurface,
            [5.0, 0.0, 0.0],
            PolygonProfile::default(),
            ArcFeature::default(),
            LineFeature::default(),
            controls,
            direction,
            360.0,
        );
        assert_eq!(mesh.faces.len(), 48);
        assert!(mesh
            .vertices
            .iter()
            .flatten()
            .all(|value| value.is_finite()));
        assert!(mesh
            .vertices
            .iter()
            .flatten()
            .all(|value| value.abs() <= 1.0 + 1e-6));
    }

    #[test]
    fn revolved_bezier_preview_is_fitted_and_has_surface_faces() {
        let controls = OpenPolylineFeature::revolved_bezier_default();
        let extent = preview_extent(
            PrimitiveKind::RevolvedBezierSurface,
            [0.0; 3],
            PolygonProfile::default(),
            LineFeature::default(),
            controls,
        );
        assert!((extent - 6.0).abs() < 1e-9);

        let mesh = make_preview_mesh(
            PrimitiveKind::RevolvedBezierSurface,
            [0.0; 3],
            PolygonProfile::default(),
            ArcFeature::default(),
            LineFeature::default(),
            controls,
            [0.0, 0.0, 1.0],
            90.0,
        );
        assert_eq!(mesh.faces.len(), 48 * 48);
        assert!(mesh
            .vertices
            .iter()
            .flatten()
            .all(|value| value.is_finite() && value.abs() <= 1.0 + 1e-6));
        assert!(
            mesh.vertices
                .iter()
                .map(|point| point[2])
                .fold(0.0_f32, f32::min)
                < -0.8
        );
        assert!(
            mesh.vertices
                .iter()
                .map(|point| point[2])
                .fold(0.0_f32, f32::max)
                .abs()
                < 1e-6
        );
    }
}
