# Technical decisions

Record accepted decisions here. Proposed items remain open until reviewed; do not infer approval from their presence.

## TD-001 — Use a Rust desktop shell with a separate OCCT kernel

- **Status:** Accepted for the initial editor
- **Decision:** Rust owns desktop presentation and application workflows through eframe/egui; a C++ library owns OCCT geometry operations behind the existing safe Rust wrapper and versioned C ABI.
- **Reason:** The user prioritizes a quick, lightweight editor, and this avoids a separate Qt toolchain and runtime while keeping the kernel headless-capable.
- **Trade-off:** The first preview is a simple projection from dimensions, not an OCCT-meshed viewport. A later feature-rich renderer may need a separate integration spike.
- **Dependencies:** eframe 0.37.0 (MIT OR Apache-2.0), rfd 0.18.0 (MIT), Rust 1.95 or newer. Exact Rust dependency resolution is recorded in Cargo.lock.
- **Validation:** Built and opened on Windows; dimension editing, box rotation, and OCCT regeneration were exercised. OCCT reported the default box valid with a volume of 200 mm³.

## TD-002 — Use an opaque C ABI for Rust/C++ communication

- **Status:** Accepted for the initial kernel boundary
- **Decision:** Expose a version-reporting C ABI, opaque shape and mesh handles, fixed-layout error values, and explicit destruction. Catch C++ exceptions at every operation boundary. ABI version 26 supports solid builders, curve and surface builders, partial revolutions, world-plane shape mirrors, transforms, B-rep booleans, linear/polar arrays, measurements, bounds, validity checks, and controlled tessellation.
- **Reason:** C ABI limits coupling and avoids exposing unstable C++ or OCCT types to Rust.
- **Trade-off:** More explicit conversion code and API versioning work.
- **Validation:** Rust checks ABI version 26, owns handles with drop-based release, and integration-tests curve lengths, surface area and tessellation, primitive validity, expected volumes, bounds, transforms, mirrors, booleans, arrays, gemstone geometry, and structured argument errors.

## TD-003 — Keep internal geometry in millimetres

- **Status:** Proposed
- **Decision:** Convert external units to millimetres at well-defined boundaries and record source units where export fidelity requires it.
- **Reason:** Jewellery dimensions are naturally expressed in millimetres and one internal unit avoids mixed-unit operations.
- **Trade-off:** Imports and UI display must convert carefully; tolerance policy needs explicit units.
- **Validation:** Unit conversion and tolerance tests in Gate 2.

## TD-004 — Separate source features from derived geometry

- **Status:** Proposed
- **Decision:** Persist typed feature definitions and parameters as the source of truth; treat kernel shapes and meshes as derived state/cache when deterministic regeneration is possible.
- **Reason:** Supports editing, dependency regeneration, and schema evolution.
- **Trade-off:** Regeneration can fail across kernel/version changes; migration and cache invalidation need design.
- **Validation:** Save/load, regeneration, and migration fixtures in Gate 3.

## TD-005 — Pin the initial Windows dependency set

- **Status:** Accepted for the initial editor; release packaging remains open
- **Decision:** Use Rust 1.95+, eframe 0.37.0, rfd 0.18.0, OCCT 8.0.1, and the existing Windows MSVC/CMake/vcpkg toolchain.
- **Reason:** This combination builds and runs the first desktop editor on the current Windows machine.
- **Next step:** Verify clean-machine packaging and finish the license inventory before distribution.

## TD-006 — License and distribution model

- **Status:** MIT selected for project-authored source code; binary distribution review remains open
- **Decision:** License project-authored code under MIT. Third-party components retain their own licenses. MIT allows commercial use and redistribution, including selling copies, as long as the required notices are kept.
- **Reason:** The user selected MIT after being informed that it permits paid redistribution.
- **Next step:** Inventory third-party notices and complete the OCCT LGPL 2.1 + Open CASCADE exception distribution review before shipping binaries.

## TD-007 — Pin OCCT through the vcpkg manifest

- **Status:** Accepted for the initial Windows kernel spike
- **Decision:** Use the vcpkg manifest and its pinned registry baseline to resolve Open CASCADE Technology 8.0.1 for the x64 Windows MSVC triplet.
- **Reason:** A manifest baseline makes the dependency selection reproducible across developer machines and CI.
- **Trade-off:** The first build compiles a large native dependency set and can take substantial time.
- **License:** OCCT 8.0.1 is distributed under LGPL 2.1 with the Open CASCADE exception; review and include the corresponding notices before distributing the application.
- **Validation:** Installed and built on Windows; the OCCT box-volume/validity smoke test passes.

## TD-008 — Store and apply object transforms

- **Status:** Implemented in the current editor prototype
- **Decision:** `.ojcad` version 16 introduced finite millimetre translation, X/Y/Z Euler rotations in degrees, positive uniform scale, optional world-plane mirror flags, optional user-entered density, one editable primitive boolean tool, one editable linear or polar array, polygon, circle, ellipse, arc, line, open polyline, revolved-profile, extrusion-surface, and revolved-surface data. ABI version 26 applies scale, rotations, translation, then enabled world-origin plane mirrors. Versions 1 through 20 remain readable; version 21 stores revolution angles.
- **Reason:** Move, rotate, and scale need to regenerate the same geometry after save and reopen, and the transform order must be deterministic.
- **Validation:** Rust round-trip and version-migration tests, OCCT transform/mass-properties/bounds tests, and CLI create/transform/inspect checks.

## TD-009 — Keep boolean inputs editable

- **Status:** Implemented for one primitive tool per project
- **Decision:** Version 3 introduced persistence of the base primitive and boolean tool parameters; version 4 added array inputs, version 5 added extrusion profile points, version 6 added polygon curve and planar-surface stages, version 7 added analytic circle stages, and version 8 adds ellipse stages. Regenerate union, difference, or intersection through OCCT. Store source parameters rather than serializing opaque kernel results; display resulting OCCT geometry after regeneration.
- **Reason:** Boolean results should remain adjustable and auditable while preserving exact B-rep geometry.
- **Trade-off:** Multi-feature boolean chains and topology references require the planned document graph and are not represented by this first schema.
- **Validation:** FFI tests cover overlapping and disjoint boxes, expected union/difference/intersection volumes, validity, and empty-result errors; project tests cover boolean round-trip and legacy versions.

## TD-010 — Build round-brilliant geometry from facets

- **Status:** Implemented as an editable geometry generator
- **Decision:** Construct a closed faceted solid from five regular 32-vertex rings parameterized by girdle diameter, total height, and table diameter. The result is a kernel solid, so transforms, B-rep booleans, measurements, tessellation, and mesh export use the same validated geometry path.
- **Reason:** A stone needs explicit, editable geometry for CAD operations and manufacturing exchange; an illustrative viewport mesh would not be sufficient.
- **Trade-off:** The proportions are a starter layout, not a cut-grade specification or a substitute for a curated gemstone library.
- **Validation:** The native smoke test checks B-rep validity and its analytically expected faceted volume. Rust tests check parameter validation, bounds, tessellation, and project round-trip.

## TD-011 — Keep linear and polar arrays as editable compounds

- **Status:** Implemented in ABI version 9 and project version 4
- **Decision:** Create an OCCT compound containing 2–64 transformed copies of the input shape. Linear arrays use an XYZ step in millimetres; polar arrays rotate around world Z by a degree increment. Persist the parameters and regenerate the compound instead of storing a flattened mesh.
- **Reason:** Arrays should remain adjustable and should participate in precise measurement and exchange workflows.
- **Trade-off:** The current polar axis is fixed to world Z, and arrays are separate solid instances; broad boolean unions are an explicit follow-up operation.
- **Validation:** FFI and native smoke checks cover copy count bounds, validity, summed volume, and expected bounds; project tests cover linear/polar serialization and prior-version migration.

## TD-012 — Persist straight-sided profile extrusion inputs

- **Status:** First implemented in ABI version 10 and project version 5; retained in current ABI 26/project 21
- **Decision:** Store 3–64 XY vertices as the source of a closed straight-sided profile, reject invalid or self-intersecting outlines, and extrude the exact wire and face along +Z. The editor previews the profile while it is being edited and persists every point.
- **Reason:** A simple editable sketch-to-solid workflow enables custom plate, pendant, and signet shapes without adding placeholder geometry tools.
- **Trade-off:** Curved sketch segments, constraints, arbitrary extrusion directions, and profile booleans are not represented yet.
- **Validation:** Rust and native kernel tests cover rectangle and concave profiles, expected volumes, bounds, self-intersection rejection, and versioned project round-trip.

## TD-013 — Build a curve-to-surface-to-solid workflow

- **Status:** Implemented as the first precision-modeling sequence
- **Decision:** Store one closed XY polyline profile as source data. Build a real OCCT wire for the curve stage, a planar OCCT face for the surface stage, and an extruded OCCT solid for the solid stage. Users can edit points in each stage and carry the same outline forward; new project version 6 preserves the active stage and profile.
- **Reason:** The user asked for Rhino-style modeling to begin with curves, then surfaces, then solids. This gives the application a real geometric progression before adding broader curve and surface commands.
- **Trade-off:** This is a closed, straight-segment profile only; it is not yet a general curve editor, constrained sketch system, NURBS surface modeller, or multi-object feature graph.
- **Validation:** C ABI and Rust tests verify wire length, face area/centroid/tessellation, extrusion volume, project round-trip, and self-intersection rejection; CLI conversion was exercised across all three stages.

## TD-015 — Add an analytic ellipse profile workflow

- **Status:** Implemented in ABI version 13 and project version 8; retained in current ABI 26/project 21
- **Decision:** Store editable X/Y radii and build an exact OCCT ellipse wire, planar face, or +Z prism. Use analytic OCCT geometry for regenerated results and a lightweight polygonal approximation only for the live editor preview.
- **Reason:** Ellipses are a common precision sketch primitive and can drive planar jewellery components without converting the source profile to a mesh.
- **Trade-off:** The ellipse is centered in XY and extrudes along +Z; rotated-plane sketching, trim curves, and arbitrary directions remain future work.
- **Validation:** Native and Rust tests cover perimeter, bounds, exact area and volume, tessellation, equal-radius degeneration to a circle, project persistence, and conversion through all three stages.

## TD-014 — Add an analytic circle profile workflow

- **Status:** Implemented in ABI version 12 and project version 7
- **Decision:** Represent a circle as an exact OCCT wire, planar disk face, or extruded cylinder from a shared saved radius. Keep the circle radius editable in the properties panel and carry it through stage changes; expose each stage through the command line as well.
- **Reason:** Jewellery sketches frequently start with circular outlines, and a circle gives a second real curve-to-surface-to-solid path alongside polygon profiles.
- **Trade-off:** The profile is a centered XY circle with straight +Z extrusion. Arbitrary planes and curved extrusion paths remain future work.
- **Validation:** C ABI smoke and Rust integration tests verify analytic circumference, disk area and tessellation, cylinder volume, project persistence, and conversion through all three stages.

## TD-016 — Add an editable open circular arc

- **Status:** Implemented in ABI version 14 and project version 9; retained in current ABI 26/project 21
- **Decision:** Store radius, start angle, and positive counter-clockwise sweep as editable project parameters. Construct a trimmed OCCT circular edge and display a sampled preview without closing its endpoints.
- **Reason:** Arcs are a basic curve command in the requested Rhino-style curve-first workflow, and their open topology must remain explicit.
- **Trade-off:** The first arc is centered in XY and exists as a curve only; arc-to-surface, sweep, and arbitrary-plane operations need their own geometric definitions.
- **Validation:** Kernel smoke and Rust integration tests check validity, arc length, expected bounds, and invalid full-circle sweep rejection; CLI tests check versioned project round-trip and OCCT regeneration.

## TD-017 — Add an editable open line curve

- **Status:** Implemented in ABI version 15 and project version 10; retained in current ABI 26/project 21
- **Decision:** Store two XY endpoints in millimetres, reject coincident or out-of-range points, and construct an exact OCCT edge in an open wire. The editor exposes both endpoints and previews their two distinct vertices.
- **Reason:** A line is the simplest open sketch primitive and a foundation for future open polylines, constraints, and curve-based surface tools.
- **Trade-off:** The first implementation is a single XY segment. Its +Z extrusion surface is supported; snapping, constraints, arbitrary planes, and curved-path operations remain future work.
- **Validation:** Native smoke, Rust FFI, and project tests cover validity, length, bounds, invalid equal endpoints, and save/load; CLI creation and inspection are exercised.

## TD-018 — Add an editable open polyline curve

- **Status:** Implemented in ABI version 16 and project version 11; retained in current ABI 26/project 21
- **Decision:** Store 2–64 ordered XY points as project data, reject non-finite, out-of-range, or duplicate neighboring points, and construct a non-closed OCCT wire. The editor permits point insertion, removal, and coordinate editing.
- **Reason:** Open polylines are a basic sketch path for later sweep and surface tools and must remain distinct from closed face boundaries.
- **Trade-off:** Self-crossing paths are allowed as wire geometry; constraints, snapping, and downstream sweeps remain future work.
- **Validation:** Native smoke, FFI, model persistence, and CLI tests cover open length, bounds, point edits, and invalid consecutive points.

## TD-019 — Build solids by revolving an editable section

- **Status:** Implemented in ABI version 17 and project version 12; retained in current ABI 26/project 21
- **Decision:** Revolve a simple closed XY polygon around the Y axis through 360°. X coordinates represent radius and must remain positive; Y is the axial height. Store and edit the profile points, and generate the exact B-rep solid through OCCT.
- **Reason:** Profile revolution is a core curve-first solid workflow for rings and turned jewellery forms.
- **Trade-off:** Partial revolutions, alternate axes, curved profile segments, and revolved surface stages remain future work.
- **Validation:** CMake smoke, Rust FFI, project persistence, and CLI checks cover analytic volume, bounds, validity, and rejection of a profile touching the axis.

## TD-020 — Extrude open curves into surface shells

- **Status:** Implemented in ABI version 18 and project version 13; retained in current ABI 26/project 21
- **Decision:** Extrude a validated open XY line or polyline along +Z using OCCT to create an open surface shell. Preserve the source endpoints or ordered polyline points and extrusion height in the project file.
- **Reason:** Rhino-style curve → surface workflows need a surface operation for open paths as well as planar faces built from closed boundaries.
- **Trade-off:** This creates an open shell, not a closed solid. It supports straight polyline segments; arbitrary vectors were added later, while curved edges and solid thickening remain future work.
- **Validation:** Native smoke and Rust/CLI checks cover shell validity, expected area, tessellation, invalid repeated points, persistence, and curve-to-surface conversion.

## TD-021 — Extrude an analytic arc into a cylindrical surface

- **Status:** Implemented in ABI version 19 and project version 14; retained in current ABI 26/project 21
- **Decision:** Preserve the arc radius, start angle, and sweep as editable parameters and extrude its exact OCCT circular edge along +Z to create a cylindrical surface shell.
- **Reason:** The arc command should continue through the same curve → surface workflow as line and polyline curves while retaining exact circular geometry in the kernel.
- **Trade-off:** This creates an open shell, not a solid. The live preview samples the analytic arc; regenerated geometry and measurements come from OCCT. Arbitrary extrusion vectors were added later; thickening remains future work.
- **Validation:** CMake smoke, Rust FFI, project persistence, and CLI tests cover exact area, bounds, validity, tessellation, invalid full-circle sweep, and conversion from an arc curve.

## TD-022 — Revolve an open profile into a surface shell

- **Status:** Implemented in ABI version 20 and project version 15; retained in current ABI 26/project 21
- **Decision:** Revolve a validated open XY profile around +Y through 360° using OCCT. Every X coordinate is a radius and must stay positive; Y is the axial coordinate. Preserve and edit the ordered profile points in the project.
- **Reason:** A Rhino-style surface toolbox should let designers create surfaces of revolution from curves, in addition to extruding them and revolving closed profiles into solids.
- **Trade-off:** This creates an open surface shell, not a solid. It supports straight profile segments and a full 360° turn; partial turns and arbitrary axes remain future work.
- **Validation:** Native smoke, Rust FFI, project persistence, and CLI conversion tests cover analytic area, bounds, validity, tessellation, axis rejection, and curve-to-surface conversion.

## TD-023 — Mirror geometry across world-origin planes

- **Status:** Implemented in ABI version 21 and project version 16
- **Decision:** Mirror B-rep geometry across the world-origin YZ, XZ, and XY planes through an explicit OCCT transform. Persist the three independent mirror flags for both the primary shape and an optional Boolean tool. Apply them after scale, rotation, and translation.
- **Reason:** Mirror is a basic Rhino-style modeling operation and must reproduce as exact geometry after project save and reopen.
- **Trade-off:** The first implementation mirrors only across world-origin planes; arbitrary mirror planes and multi-object results remain future work.
- **Validation:** Native smoke, Rust FFI, and CLI/project tests cover plane selection, B-rep validity, preserved volume, reflected bounds, saved Boolean-tool settings, and older project compatibility. The editor mirrors the same plane selection in its live preview.

## TD-024 — Extrude open curves along an editable 3D direction

- **Status:** Implemented in ABI version 22 and project version 17; retained in current ABI 26/project 21
- **Decision:** Add vector-based OCCT extrusion for open lines, polylines, and circular arcs. Store a finite, non-zero XYZ direction with the surface feature; the saved height is the travel distance, so the kernel normalizes the direction before building the surface shell. Keep the original +Z ABI calls as compatibility wrappers, expose direction components in the editor, and provide a CLI command to update them.
- **Reason:** Rhino-style curve → surface workflows need a general extrusion vector rather than limiting designers to the world Z axis.
- **Trade-off:** This creates an open shell, not a closed solid. Curved polyline segments, surface thickening, and unrestricted sweep directions on other profile tools remain future work.
- **Validation:** Native smoke, Rust FFI, and CLI project tests cover non-axis-aligned displacement, exact surface area and bounds, zero-direction rejection, project version 17 round trips, and version 16 compatibility.

## TD-025 — Extrude closed profiles along an editable 3D direction

- **Status:** Implemented in ABI version 23 and project version 18; retained in current ABI 26/project 21
- **Decision:** Extend vector extrusion to closed polygon, circle, and ellipse profiles. Normalize the saved XYZ vector so the height parameter remains the travel distance. Keep existing +Z entry points as compatibility wrappers and serialize direction values only in project version 18 or newer.
- **Reason:** The curve → surface → solid workflow should let a designer tilt the solid extrusion without changing the source XY profile, using the same direction controls as open-curve surface extrusions.
- **Trade-off:** These profiles remain centered/oriented in XY; an extrusion with no Z component cannot produce a volumetric solid and is rejected by OCCT. Arbitrary sketch planes and profile-as-boolean-tool remain future work.
- **Validation:** Native smoke, Rust FFI, CLI persistence, and compatibility tests cover polygon/circle/ellipse volume and bounds, non-axis-aligned displacement, zero-direction rejection, version 18 round trips, default-direction migration from version 17, and rejection of unsupported old-version direction fields.

## TD-026 — Add editable cubic Bezier curves and extrusion surfaces

- **Status:** Implemented in ABI version 24 and project version 19; retained in current ABI 26/project 21
- **Decision:** Store exactly four finite XY control points, create an exact OCCT cubic Bezier edge behind the C ABI, and extrude that curve into a surface shell along a normalized 3D direction. Expose the four editable points in the Rust editor and CLI, use sampled points only for the live preview, and persist the new feature in project version 19 while retaining compatibility with versions 1 through 18.
- **Reason:** Designers need a smooth freeform curve stage that continues into the same curve → surface modeling flow as line, polyline, and arc tools.
- **Trade-off:** This first spline tool is cubic and has four control points; arbitrary degree, interpolation curves, NURBS editing, and constraints remain future work.
- **Validation:** Native smoke, Rust FFI, GUI preview, project round-trip, CLI conversion, and compatibility tests check curve length, surface area, bounds, validity, four-point validation, and version 18 rejection for the new feature.

## TD-027 — Revolve cubic Bezier curves into surface shells

- **Status:** Implemented in ABI version 25 and project version 20; retained in current ABI 26/project 21
- **Decision:** Revolve an exact four-control-point cubic Bezier wire through 360° around the Y axis. Require every control point to have positive X radius, use sampled curve points only for the live viewport preview, and preserve the controls in the project document. Add a direct curve-to-surface command and an editor action alongside Bezier extrusion.
- **Reason:** The curve → surface workflow should let designers take the same editable smooth profile into either an extrusion surface or a surface of revolution.
- **Trade-off:** The first operation uses a full revolution around Y; partial angles, alternate axes, and profiles that touch or cross the axis remain unsupported.
- **Validation:** Native smoke, Rust FFI, GUI preview, project-version compatibility, and CLI tests check surface validity, analytic area and bounds, four-control-point validation, positive radius, and rejection of version 19 for the new feature.

## TD-028 — Support partial revolutions for open-profile surfaces

- **Status:** Implemented in ABI version 26 and project version 21
- **Decision:** Revolve open polyline and cubic Bezier profiles around +Y through any finite angle greater than 0° and up to 360°. Keep the previous full-turn ABI entry points as 360° wrappers, store the angle in new project files, and migrate older revolved-surface projects to 360°.
- **Reason:** A partial turn is a standard surface-of-revolution tool and gives designers control over open shells without changing their source profile.
- **Trade-off:** The axis remains +Y and the current tools produce surface shells; partial revolved solids, alternate axes, and angles at or below 0° remain unsupported.
- **Validation:** Native smoke, Rust FFI, GUI preview math, CLI/project round-trip, and migration tests check a 90° surface's validity, analytic area and bounds, angle limits, and preservation of version 20 full-turn projects.

## TD-029 — Store multiple scene objects and place them in the viewport

- **Status:** Implemented for the initial desktop scene workflow
- **Decision:** Desktop `.ojcad` files use a version 22 scene envelope containing ordered objects with stable numeric IDs and the existing editable version 21 feature parameters. Versions 1–21 load as one scene object. The active tool places additional objects on the XY workplane; viewport picking and the object list select an object, and drag or numeric transform edits move it. Geometry remains owned by the OCCT kernel behind the Rust wrapper; tessellation is derived preview data.
- **Reason:** A CAD project needs a persistent scene where users can place and edit more than one model without replacing prior work.
- **Trade-off:** The first scene format has independent objects rather than a full dependency graph, shared feature history, layers, or cross-object constraints. Desktop undo/redo is bounded to common session edits; the command-line editor remains single-object and writes version 21 files.
- **Validation:** CLI tests cover empty and multi-object round trips, stable IDs after deletion, legacy single-object migration, workplane projection, and scene picking; the desktop Release build and OCCT-backed CLI suite were verified.

## TD-030 — Add a typed CAD command bar

- **Status:** Implemented for the initial viewport workflow
- **Decision:** Keep a single-line command bar visible in the editor. Map known tool names and fixed editing commands to typed Rust actions; accept optional millimetre dimensions for tools, selection by stable object ID, numeric movement, view presets, display mode, fit, and save.
- **Reason:** A command-driven workflow makes common CAD actions quick to repeat while keeping the viewport as the place to position new geometry.
- **Trade-off:** This first version is a fixed command set without command history, macros, arbitrary scripting, or Rhino command aliases beyond the tool names. Scene undo/redo is available through fixed commands but does not record command text.
- **Validation:** A Windows Release build completed after the command bar was added. Desktop interaction still needs a live UI walkthrough.

## TD-031 — Provide a four-view CAD layout

- **Status:** Implemented for the initial scene editor
- **Decision:** Support single-view and four-view layouts with independent camera, zoom, and pan state for Top, Front, Right, and Perspective views. Place new objects on each view's construction plane and move selected objects along that view's axes.
- **Reason:** Orthographic views make positioning and dimension checks practical while keeping a perspective view available for overall shape inspection.
- **Trade-off:** View layout and camera state are currently session settings; there is no layer system or saved per-project viewport arrangement.
- **Validation:** Rust tests cover front/right construction-plane mapping and front-view movement; all CLI tests and a Windows Release build passed. A live four-view visual walkthrough remains to be completed.

## TD-032 — Support group selection and transforms

- **Status:** Implemented for click, window, and crossing selection
- **Decision:** Keep one active object for property editing and measurement, while storing a set of selected object IDs for viewport highlighting and group transforms. Shift/Ctrl-click toggles membership; left-to-right box drags select fully enclosed objects and right-to-left drags select crossing geometry. Dragging or `Move dx dy dz` translates the selection; `Rotate x y z` and `Scale factor` rotate or uniformly scale it around the shared object-origin center.
- **Reason:** Designers routinely position related stones, prongs, and setting parts together while retaining per-object parametric properties.
- **Trade-off:** The move gumball constrains translation to world X/Y/Z and the world XY/XZ/YZ planes; lasso selection remains unimplemented.
- **Validation:** Rust tests verify that group translation updates every selected object's saved transform and preview coordinates while leaving unselected objects unchanged; the full CLI suite is run for this change.

## TD-033 — Add a world-axis move gumball

- **Status:** Implemented for single and group translation
- **Decision:** Show color-coded world X, Y, and Z move handles at the average transform origin of the selected objects in each viewport. Dragging a handle projects pointer motion onto that axis and translates the entire selection; free dragging and numeric movement remain available.
- **Reason:** Axis-constrained viewport movement makes precise object placement direct and familiar to CAD users.
- **Trade-off:** This decision covers the Move mode. Rotate and Scale modes use world axes; their snap behavior and lasso selection remain future work.
- **Validation:** UI geometry tests cover visible-axis picking, axis-constrained screen-to-world deltas, and hidden axes; the full CLI test suite and Release build are run.

## TD-034 — Add bounded session undo/redo for scene edits

- **Status:** Implemented for common object edits
- **Decision:** Keep a 48-step in-memory command stack for object placement, deletion, regeneration, translation, rotation, and scaling. Store model snapshots for add/delete/rebuild/group-transform operations and per-object world translation deltas for moves. Clear history when creating or opening a project; expose undo/redo through Ctrl+Z/Ctrl+Y, command-bar commands, and toolbar buttons.
- **Reason:** CAD users need to recover from common editing mistakes without restarting a scene, while keeping undo responsive for group moves.
- **Trade-off:** History is session-only and does not yet cover every property edit or persist with the project. A full transaction/feature-history system remains a separate architecture milestone.
- **Validation:** Rust tests cover reversible group translations and scene-command application; all CLI tests and the Windows Release build are run.

## TD-035 — Add CAD-style window and crossing selection

- **Status:** Implemented for viewport object selection
- **Decision:** A primary drag on empty canvas selects fully enclosed projected geometry when dragged left-to-right and crossing geometry when dragged right-to-left. Shift/Ctrl makes either box or click selection additive. Primary dragging on an object or move gumball remains a transform; secondary dragging orbits, and middle dragging pans. Escape cancels a marquee or leaves placement mode.
- **Reason:** Window and crossing selection are familiar CAD workflows for building a multi-object selection directly in the viewport.
- **Trade-off:** Selection uses the projected tessellated geometry; lasso selection, topology-level selection, and layer filters remain future work.
- **Validation:** UI geometry tests cover full containment, crossing intersection, and existing scene picking; all CLI tests and the Windows Release build are run.

## TD-036 — Snap viewport placement to construction geometry

- **Status:** Implemented for active-tool placement and object moves
- **Decision:** Add session toggles for a configurable construction-grid snap (F9, 0.01–1000 mm) and a 12 px curve-vertex snap (F3). Grid snapping and the adaptive construction grid follow the active Top/Isometric, Front, Right, or custom view plane. Curve snapping targets line, open-polyline, Bezier, and arc endpoints plus the saved vertices of closed polylines; when both modes are enabled, a nearby curve vertex takes priority. These snaps apply to tool placement and free selected-object moves. During axis/plane gumball moves, grid snapping changes only allowed coordinates, while nearby curve vertices snap the allowed coordinates without changing locked coordinates; selected objects are excluded as snap targets.
- **Reason:** Designers need repeatable placement and alignment from the blank canvas without having to enter every location numerically.
- **Trade-off:** Solid topology snaps, curve midpoints/centers, and snap behavior for rotation/scale remain future work.
- **Validation:** UI geometry tests cover grid mapping on Top/Front/Right, exact curve-vertex priority, grid fallback, constrained transform snapping, and custom-view plane preservation; all 58 CLI tests and the Windows Release build are run.

## TD-037 — Transform a selected group around its shared center

- **Status:** Implemented for numeric group rotation and uniform scale
- **Decision:** Add `Rotate x y z` and `Scale factor` command-bar operations for the current selection. Both operate around the average selected object origin, compose with each object's existing Euler rotation and scale, account for world-plane mirrors, regenerate all selected objects before applying any changes, and store the group change as a single undoable scene edit.
- **Reason:** Group editing should preserve the relative layout of selected jewelry components and remain correct after save/reopen.
- **Trade-off:** Per-object non-uniform scaling remains unsupported; rotation and scaling use axis handles or numeric group commands.
- **Validation:** UI geometry tests cover pivot math, rotation composition, mirror-aware coordinates, group translation undo, and multi-object transform history; all CLI tests and the Windows Release build are run.

## TD-038 — Add viewport gumball rotation and scale modes

- **Status:** Implemented for world-axis rotation and uniform group scale
- **Decision:** Add Move, Rotate, and Scale gumball modes. Move keeps the existing world-axis arrows; Rotate draws color-coded projected rings for world X/Y/Z and maps ring-pointer motion to incremental axis rotation; Scale reuses world-axis handles with square endpoints and exponential positive scaling. A drag updates tessellated previews incrementally, regenerates the affected scene objects on release, and records one group snapshot for undo. Escape restores the pre-drag transforms.
- **Reason:** Designers need direct viewport manipulation for common transforms, with selection layout, saved feature parameters, and undo all staying in sync.
- **Trade-off:** Handles are world-axis only. Plane/free rotation, non-uniform scale, local-axis mode, and snapping transforms remain future work.
- **Validation:** UI geometry tests cover ring visibility and rotation angle, axis scale mapping, mirror-aware transforms, group undo/redo, and scene persistence; all CLI tests and the Windows Release build are run.

## TD-039 — Add world-plane move handles

- **Status:** Implemented for XY, XZ, and YZ group translation
- **Decision:** Add three translucent plane handles to Move mode. Each handle occupies a bounded patch between the positive world-axis arrows; dragging solves pointer motion against both projected world axes and translates the selected objects in that plane. Hide handles that project edge-on. Plane drags share the existing grouped move history and undo behavior.
- **Reason:** Assembly work often needs precise two-axis movement while keeping the third coordinate fixed.
- **Trade-off:** Plane handles apply only to Move mode. Plane rotation, plane scale, and local-axis handles remain future work.
- **Validation:** UI geometry tests verify visible-plane picking, edge-on hiding, world-plane delta mapping, and group translation; all CLI tests and the Windows Release build are run.

## TD-040 — Apply construction snaps to viewport moves

- **Status:** Implemented for free, axis, and plane translation
- **Decision:** Reuse the F9 construction-grid and F3 curve-vertex toggles during selected-object dragging. Free drags snap the selection origin on the active construction plane. Axis and plane gumball drags snap only their allowed world coordinates, preserving the locked coordinates. Curve snaps exclude selected objects, project onto the active drag plane, and take priority over grid snaps when a vertex is within 12 screen pixels.
- **Reason:** Designers need predictable placement alignment while moving existing parts, without breaking the gumball's axis or plane constraint.
- **Trade-off:** Rotation and scale snapping, midpoint/center snaps, and solid topology snaps remain future work.
- **Validation:** UI geometry tests cover constrained grid rounding, snapping to an unselected curve vertex, and view-plane preservation; all CLI tests and the Windows Release build are run.

## TD-041 — Copy selected scene objects

- **Status:** Implemented for interactive base-point copies, repeated targets, and quick offset copies
- **Decision:** `Copy` starts a viewport command: the first click sets the base point and later clicks place copies at target points until Escape. A translated ghost and base-to-target guide preview the placement. Each target appends a group copy with new stable IDs as one undoable scene edit; copies retain their source parameters and transforms and persist in the normal scene save format. `Copy dx dy dz`, the Duplicate button, and Ctrl+D remain quick-copy options.
- **Reason:** Designers need both point-driven placement and quick repeat copies for stones, prongs, and related parts while keeping each copy independently editable.
- **Trade-off:** Ctrl+D uses a 1 mm world-X offset, or the active grid spacing if larger; users can enter a precise vector with `Copy dx dy dz`. Interactive base and target points use the active viewport's construction plane and its enabled grid or curve-vertex snaps.
- **Validation:** CLI UI tests cover mirrored offsets, live non-mutating preview, repeated group placements, per-placement undo/redo, stable IDs, and scene serialization round-trip; the CLI test suite and Windows Release build are run.

## TD-042 — Draw basic curves from viewport points

- **Status:** Implemented for lines, open polylines, and closed polyline profiles
- **Decision:** Selecting one of these tools starts a viewport point-drawing command. Line completes after two points; open polylines and closed profiles accept successive vertices until Enter, double-click, or Finish curve. F9/F3 snaps apply to each point, Ctrl+Z removes the latest draft point, and Escape cancels the draft. Store points in local XY coordinates and orient the feature with a transform derived from the starting viewport's construction-plane basis, preserving the existing versioned feature schema.
- **Reason:** Basic curve creation should happen directly in the modeling view and feed existing profile, surface, and solid workflows without requiring users to enter every vertex in a side panel.
- **Trade-off:** A draft stays bound to the viewport where its first point was set. Editing curves as a full constraint sketch, arbitrary 3D splines, and multi-curve topology operations remain future work.
- **Validation:** CLI UI tests cover point collection, construction-plane mapping across Top/Front/Right/custom views, OCCT shape validity and lengths, undo/redo, and project serialization round-trip.

## TD-043 — Persist Rhino-style scene layers

- **Status:** Implemented for named layers, active-layer placement, assignment, visibility, locks, display colors, select-by-layer, layer renaming, and undoable deletion of empty non-default layers
- **Decision:** Upgrade desktop scene files to version 24. Each stable-ID object references a layer; each layer stores a unique name, display color, visibility, and lock state. Persist the active layer. New viewport objects use the active visible, unlocked layer. Layer assignment and deletion are undoable; select-by-layer replaces the current selection with visible, unlocked objects on the chosen layer. Hidden objects leave the viewport and selection; locked objects cannot be placed, moved, transformed, regenerated, or deleted. Names must be unique, printable, and at most 64 characters. Only empty non-default layers can be deleted, so object references remain valid. Migrate version 22 objects to the Default layer and read version 23 layer data with Default active.
- **Reason:** A multi-object CAD canvas needs scene organization and predictable object protection, and projects must reopen with the same working context.
- **Trade-off:** Nested layers, per-object materials, and saved undo history remain future work. CLI editing continues to operate on single-feature version 21 files.
- **Validation:** Round-trip tests cover multiple layers, active-layer persistence, visibility, locks, object assignment, and version 22/23 migration. UI tests cover layer selection, assignment, layer-deletion undo/redo, and visibility/lock behavior, including restoring earlier object history after deletion; Windows OCCT-backed CLI tests run when `OPENJEWELCAD_KERNEL_DLL` points at the built kernel.

## TD-044 — Select objects by type and feature similarity

- **Status:** Implemented for tool type and identical saved feature settings
- **Decision:** Selection commands collect only visible, unlocked objects. Select by type matches the active object's `PrimitiveKind`. Select similar matches the complete saved feature model after replacing its placement transform with identity, so dimensions, profile data, Boolean settings, patterns, and material density must also match.
- **Reason:** Designers need fast ways to gather repeated components across a multi-object scene without including hidden or locked geometry.
- **Trade-off:** This first similarity rule is exact structural equality of feature settings; it does not infer geometric equivalence across different tools or dimensions, and it replaces rather than extends the current selection.
- **Validation:** UI tests cover same-type objects with different dimensions, same-setting objects at different transforms, and hidden or locked exclusions.

## TD-045 — Hide and show individual scene objects

- **Status:** Implemented for object-list visibility controls, Show hidden, persistence, and session undo/redo
- **Decision:** Upgrade desktop scene files to version 25 and persist a visibility boolean on every object, defaulting to visible when migrating versions 22–24. Keep object visibility independent from layer visibility. Hidden objects remain in the object list, but are excluded from viewport drawing, picking, selection, transforms, and camera fitting; the eye control or Show hidden restores them. Visibility changes are ordinary session-undoable scene edits.
- **Reason:** Designers need to isolate parts while keeping them in the project and preserving their layer state.
- **Trade-off:** Visibility undo history is session-only; the saved project retains visibility but not the undo stack.
- **Validation:** UI tests cover hidden-object save/reopen, viewport picking and selection exclusion, Hide/Show, and undo/redo; project parsing migrates versions 22–25 to visible-by-default objects.

## TD-046 — Name objects in the scene manager

- **Status:** Implemented for object-list labels, selected-object rename, persistent names, copied names, and session undo/redo
- **Decision:** Upgrade desktop scene files to version 26. Give every object a printable 1–64 character name, generated from its tool type and stable ID. Let the selected object be renamed in Properties; trim surrounding whitespace and reject empty, control-character, or overlength names. Names may repeat because stable IDs keep objects distinguishable. Copy names receive a unique copy suffix. Preserve names through transforms, regeneration, history, save, and reopen; migrate versions 22–25 with generated names.
- **Reason:** A scene manager should identify repeated jewelry parts by the designer's chosen name instead of only by tool type and ID.
- **Trade-off:** Names are scene labels, not parametric feature names or dependency identifiers; nested object folders and group names remain future work.
- **Validation:** UI tests cover rename validation, undo/redo, copy naming, and save/reopen; scene parsing migrates older scene versions.

## TD-047 — Persist flat scene groups

- **Status:** Implemented for Group/Ungroup, grouped selection, copied group membership, persistence, and session undo/redo
- **Decision:** Upgrade desktop scene files to version 27 and persist an optional group ID per object plus the next available group ID. Group assigns one fresh ID to the visible, unlocked selected objects; Ungroup clears the memberships for any selected groups. Selecting one selectable group member selects its other selectable members, including viewport clicks, object-list selection, type/similar selection, and window selection. Copying grouped objects allocates new group IDs while keeping copied members together. Group edits participate in session undo/redo; older scene versions migrate with all objects ungrouped.
- **Reason:** Designers need to organize related jewelry components and move or transform them as a selection without losing their individual feature definitions.
- **Trade-off:** Groups are flat, unnamed, and have no independent visibility, locking, or saved history. Nested folders and named groups remain future work.
- **Validation:** UI tests cover group selection, Group/Ungroup undo/redo, copying, and save/reopen; migration tests cover versions 22–26.

## TD-048 — Lock individual scene objects

- **Status:** Implemented for per-object Lock/Unlock, persistent lock state, selection/edit protection, and session undo/redo
- **Decision:** Upgrade desktop scene files to version 28 and persist a lock flag for every scene object. The object manager can lock or unlock each item independently of its layer. Locked objects remain visible in the scene list and viewport, but cannot be selected, moved, transformed, regenerated, copied, or deleted; their visibility can still be changed from the manager. Lock changes use the normal scene undo/redo history, and versions 22–27 migrate with objects unlocked.
- **Reason:** Jewelry designers need to protect completed stones or components while positioning neighboring parts and settings.
- **Trade-off:** Lock history is session-only, and the project saves only the current lock state. Layer locks remain an additional coarse control.
- **Validation:** UI tests cover protected group members, selection and transform exclusion, save/reopen, and lock undo/redo; migration tests cover versions 22–27.

## TD-049 — Delete a multi-object selection atomically

- **Status:** Implemented for the object manager, Delete/Erase command, order-preserving scene undo/redo, and protection of hidden or locked objects
- **Decision:** Delete removes every visible, unlocked object in the current selection as one scene history edit. The object manager exposes Delete selected, and the command bar accepts Delete or Erase. Hidden objects, object-locked items, and objects on locked layers remain in the scene. Undo restores deleted items at their original positions; redo removes them again.
- **Reason:** Scene editing needs a predictable way to remove a group of parts without repeating a single-object delete action or losing scene order when undoing.
- **Trade-off:** Multi-delete uses the existing bounded session history; deletion is not stored as a separate persistent history record.
- **Validation:** UI/core tests cover mixed selections, locked/hidden protection, original object order, and command-bar Delete/Undo/Redo behavior.
