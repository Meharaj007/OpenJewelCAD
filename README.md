# Open Jewel CAD

Open Jewel CAD is an early-stage, Windows-first jewellery CAD project. The long-term goal is a professional design and manufacturing application built around accurate geometry, editable parameters, and dependable workflows. The current alpha candidate is **0.1.0-alpha.1**.

> **Project stage:** the desktop editor now follows curve → surface → solid paths: edit closed profiles, create planar faces, extrude closed profiles along editable 3D directions, extrude line/polyline/arc/cubic Bezier curves into surface shells, and revolve open polyline or cubic Bezier profiles through an editable angle from 1° to 360°. It also creates analytic circles and ellipses; eight solid primitives; a parametric ring band; and a faceted round-brilliant stone. It supports transforms and arrays, B-rep union/difference/intersection with a second primitive, OCCT measurements, and binary STL or OBJ export. Broader jewellery builders and brush-based sculpting remain planned.

## Goals

- Build accurate, unit-aware geometry in millimetres with explicit tolerances and useful validation errors.
- Create a parametric document and feature-history system with safe regeneration and undo/redo.
- Add jewellery workflows for rings, pendants, bangles, earrings, chains, gemstones, and settings.
- Combine precise Rhino-style B-rep modeling with a separate ZBrush-inspired sculpt workflow for organic forms, using shared units, projects, materials, and export.
- Support manufacturing estimates and carefully verified import/export formats.
- Keep geometry processing headless-testable, preserve user projects, and keep the core useful offline.
- Explore AI-assisted design only through validated CAD commands; generated images are not manufacturing geometry.

## What is implemented

Current implementation:

- Rust workspace and the `openjewelcad-geometry` crate.
- Finite millimetre values, 3D points and vectors, displacement and distance, vector scaling, dot/cross products, and normalization.
- Validated axis-aligned bounds with dimensions, volume, union, and tolerance-aware containment checks.
- Typed errors for invalid numeric values, zero-length directions, invalid bounds, and invalid tolerances.
- A document crate with stable feature IDs, dependency ordering, missing-reference and cycle checks, and revision tracking.
- A C++ OCCT kernel exposed through ABI version 26: create solid primitives, open lines and polylines, cubic Bezier curves, arcs, closed polygons, circles, and ellipses; planar faces, exact open line/polyline/arc/Bezier and partial/full revolved-profile surface shells, closed-profile extrusions along editable 3D directions, and revolved solids; transform, mirror, boolean-combine, and array shapes; and report length, mass properties, bounds, and validity.
- A Rust FFI crate that loads the kernel DLL, checks its ABI version, owns shape handles safely, and converts kernel errors.
- A Rust desktop app that opens to a project manager with create/open actions, a persisted recent-project list, and a folder browser for `.ojcad` files.
- A modern dark editor workspace with a left primitive toolbox, an object list, and a fitted central viewport. Switch between one large view and a four-view Top/Front/Right/Perspective layout with independent camera navigation.
- A multi-object canvas workflow: choose a tool and click a viewport repeatedly to place objects on its construction plane. Ordinary shape tools show a translucent preview under the snapped cursor before placement. New objects go to the active layer while existing objects stay in the scene. Create and rename layers, choose the active layer, select all visible unlocked objects on a layer, and assign selected objects. Select by tool type or select similar features with matching saved settings; similar selection ignores placement transforms. Toggle layer visibility and locks. Lock or unlock individual objects from the scene list. Delete empty layers with Undo support; layers with objects and the Default layer are protected. Line and circle tools use two viewport clicks; ellipse uses three; **Rectangle** makes a closed profile from two opposite corners, and **Arc** uses center, start, and counter-clockwise endpoint clicks. Open and closed polyline tools draw from successive clicks with live previews. Finish an open polyline with **Enter**, double-click, or **Finish curve**, and finish a closed profile with **Enter** or **Finish curve**. Ctrl+Z removes the last point while a draft is active. Grid Snap (**F9**) uses a configurable millimetre spacing, and Curve Vertex snap (**F3**) targets exact curve endpoints and polyline corners during drawing, placement, and moves. Click or drag a window/crossing box to select models, use Shift/Ctrl to add to a selection, then move, rotate (`Rotate x y z`), uniformly scale (`Scale factor`), or copy the whole selection interactively: start `Copy`, click a base point, then click target points to place repeat copies with a live ghost preview. Press **Esc** to finish. Use `Copy dx dy dz` or **Ctrl+D** for a quick offset copy.
- A viewport gumball with Move, Rotate, and Scale modes. Color-coded X/Y/Z handles translate or scale the selection; translucent XY/XZ/YZ patches move it in a plane; projected axis rings rotate it. Move snapping preserves the selected handle's axis or plane, and one drag is one undo step.
- Session undo/redo for placing, copying, deleting one or more selected objects in one step, regenerating, moving, rotating, and scaling scene objects, plus deleting empty layers; use **Ctrl+Z**, **Ctrl+Y**, or the editor buttons. **Ctrl+D** copies the current selection by 1 mm along X, or by the active grid spacing when that is larger. Delete removes the current editable selection together as one undoable change; hidden and locked objects stay in the scene. The bounded history lasts for the open session and is not stored in `.ojcad` files.
- A safe new-canvas workflow: use **New** or **Ctrl+N** to reset the modeling tools and start blank; when the scene contains objects, choose to save, discard, or cancel first.
- A persistent CAD command bar: enter a tool name with optional dimensions (for example, `Box 10 10 2`), then click the viewport to place it; choose `Line`, `Arc`, `Rectangle`, `Open polyline`, or `Closed polyline` to draw geometry directly on the canvas. Use `Finish` to complete a curve, `Undo` to remove a draft point, `Select 3`, `Copy` then click base and target points, `Copy 2 0 0`, `Move 1 0 0`, `Top`, `Fit`, `Wireframe`, `Shaded`, or `Save` for common editing actions.
- World-plane mirror controls for the model and Boolean tool, with live preview, exact OCCT regeneration, and saved mirror settings.
- A searchable modeling-tool palette, opened with **Ctrl+K**, so curve, surface, solid, and jewelry generators can be found by name.
- Binary STL and Wavefront OBJ export from OCCT tessellation, available in the editor and command line; mesh output coordinates are millimetres.
- Exact solid union, difference, and intersection using a second primitive as the tool, with persistent editable inputs and exact OCCT mesh preview after regeneration.
- Editable linear and circular arrays with up to 64 copies, non-degenerate spacing/angle validation, exact OCCT compound geometry, and a responsive fitted preview.
- A ring band generator with editable inner diameter, wall thickness, and band width, built and measured as an exact OCCT hollow solid.
- A round-brilliant gemstone generator with editable girdle diameter, total height, and table diameter. OCCT builds a closed faceted solid that can be transformed, measured, boolean-combined, and exported.
- An editable polygon profile with 3–64 vertices, live coordinate editing, self-intersection validation, exact OCCT extrusion along an editable 3D direction, and 360° revolve around the Y axis when all profile points stay at positive radius. The curve editor builds dimensioned rectangles, regular polygons, and ring cross sections; generated points stay editable.
- Rhino-style workflows: create a closed polyline curve, convert it into a planar surface, then extrude or revolve that same profile into a solid. Open line, polyline, arc, and cubic Bezier curves can be extruded along any non-zero 3D direction; open polyline and cubic Bezier profiles can also be revolved around Y through 1°–360° to form valid surface shells. Desktop scene format version 28 stores stable-ID objects on named layers, including saved layer and object visibility, per-object locks, colors, object names, group membership, and the active layer. Object names can be edited in Properties and survive copies, save, and reopen. Groups select together, Group/Ungroup is undoable, and copied groups keep separate membership IDs. Object Lock/Unlock prevents accidental selection, movement, copying, geometry edits, and deletion; lock changes are undoable and saved. Hide/Show is undoable. Versions 22–27 migrate to the current scene format; single-object versions 1–21 remain readable.
- A circle workflow: create a true OCCT circle curve, convert it to a planar disk, and extrude the same saved radius into a cylinder along a chosen 3D direction. Project version 7 introduced these stages; current saves use version 21.
- An ellipse workflow: create an exact OCCT ellipse, convert it to a planar face, then extrude the saved X/Y radii into a solid along a chosen 3D direction. Project version 8 introduced these stages; current saves use version 21.
- An open arc curve with editable radius, start angle, and counter-clockwise sweep. It is saved as an exact OCCT circular edge; introduced in project version 9.
- An open line curve with editable XY endpoints, exact OCCT geometry, length validation, and a two-endpoint preview. Project version 10 introduced endpoint persistence.
- An open polyline with 2–64 ordered editable XY points, exact OCCT wire geometry, measured length, endpoint markers, and project persistence introduced in version 11.
- A cubic Bezier curve with four editable XY control points, exact OCCT curve geometry, measured length, a smooth viewport preview, and extrusion and partial/full revolution paths to OCCT surface shells. Current saves use project version 21.
- Curve editing that reverses line, open-polyline, and closed-polyline direction, and closes an open polyline into a validated closed curve. Both operations are available in the editor and through `curve-reverse` / `curve-close` project commands.
- Open line, polyline, and arc surface tools create valid OCCT shells with exact area and tessellation. They retain and edit their source curve geometry, extrusion distance, and 3D direction in the UI and project file. Revolved surfaces retain their positive-radius open profile and editable 1°–360° turn angle around Y.
- An analysis panel that reports solid validity, volume, surface area, center of mass, and axis-aligned bounds from OCCT, with an optional custom-density metal weight estimate.
- A command-line interface with versioned `.ojcad` projects, curve and profile editing, curve → surface conversion, transforms, mirrors, booleans, arrays, measurement, STL/OBJ export, and `surface-direction` for open-curve extrusion vectors.
- Unit tests for geometry and feature-graph behavior.
- A CMake/vcpkg smoke test that builds all eight OCCT solids and verifies their volumes and validity.

The Bezier phase is verified by the Rust workspace tests, the CMake kernel smoke test, and a headless CLI run that created a cubic curve, edited a control point, converted it to a surface, changed its extrusion direction, and inspected the valid OCCT result. The CLI suite now also covers multi-object scene persistence, legacy single-object project migration, workplane coordinate mapping, and viewport selection/picking. The smoke test covers OCCT curve/surface creation, solid primitives, transforms, booleans, arrays, measurements, and tessellation.

## What is next

Feature work follows the full command inventory and nine-phase roadmap in [TOOL_INVENTORY.md](TOOL_INVENTORY.md). The architecture review gate in [DEVELOPMENT_ROADMAP.md](DEVELOPMENT_ROADMAP.md) must be completed before broad product implementation.

See the [development roadmap](DEVELOPMENT_ROADMAP.md) for stage gates and the [architecture](ARCHITECTURE.md) for the proposed boundaries.

## Technology direction

- **Rust:** application services, project/document model, commands, persistence, background work, and the current eframe/egui desktop prototype.
- **C++ and OCCT:** CAD kernel operations and jewellery geometry.
- **CMake and Cargo:** native and Rust builds.

The viewport displays visible scene objects together, supports click and window/crossing selection, and uses OCCT tessellation after regeneration. The scene list shows editable object names and tool types, with the selected object's name editable in Properties. Layers control visibility, locking, display color, object assignment, and the destination for newly placed objects; each object also has its own saved Hide/Show control. Hidden objects stay in the object list and can be restored there or with Show hidden. Object Hide/Show is undoable and hidden geometry is excluded from drawing, picking, selection, transforms, and camera fitting. Group/Ungroup organizes selected objects, and selecting one visible group member selects its other selectable members. Delete selected removes the current editable selection as one undoable action while protecting hidden or locked parts. Object Lock/Unlock is undoable, persists on save, and protects locked parts from selection, transforms, copying, geometry edits, and deletion. Drag selected objects or use the Move/Rotate/Scale gumball; move handles include world axes and XY/XZ/YZ planes. Interactive Copy uses a base point, live translated ghost preview, and repeat target clicks; each target is one undoable scene edit and receives its own saved name. Copies remain parametric and persist in the ordinary `.ojcad` scene document. Left-to-right empty-space drags select objects fully inside the window, while right-to-left drags select geometry crossing the box. Right-drag orbits, middle-drag pans, and wheel zoom and Fit keep the scene framed inside the clipped view. Mesh export uses OCCT tessellation at 0.05 mm linear deflection and 0.35 rad angular deflection. Desktop `.ojcad` scene saves use version 28 and migrate versions 22–27; single-object versions 1 through 21 remain readable. The command-line editing tools still write single-object version 21 files.

## Build and test (Windows)

Install Visual Studio with **Desktop development with C++**, CMake, Git, and vcpkg. Set `VCPKG_ROOT` to the vcpkg checkout that matches the baseline pinned in `vcpkg.json`. From a Visual Studio Developer PowerShell at the repository root:

After building the OCCT kernel once, double-click [Start-OpenJewelCAD.bat](Start-OpenJewelCAD.bat) to open the desktop editor. The launcher finds the Debug or Release kernel, refreshes the Rust app when Cargo is installed (or uses an existing app build), and sets the kernel DLL search path for startup. A fresh checkout still needs the native kernel prerequisites installed and built first.

```powershell
$env:VCPKG_ROOT = "$HOME\Documents\vcpkg"
cmake -S . -B build -DCMAKE_TOOLCHAIN_FILE="$env:VCPKG_ROOT\scripts\buildsystems\vcpkg.cmake" -DVCPKG_TARGET_TRIPLET=x64-windows
cmake --build build --config Debug
ctest --test-dir build -C Debug --output-on-failure
$kernelDir = (Resolve-Path .\build\Debug).Path
$env:OPENJEWELCAD_KERNEL_DLL = "$kernelDir\openjewelcad_kernel.dll"
$env:PATH = "$kernelDir;$env:PATH"
cargo check --workspace
cargo test --workspace
cargo run -p openjewelcad-cli --
cargo run -p openjewelcad-cli -- gui
cargo run -p openjewelcad-cli -- box new sample.ojcad 2 3 4
cargo run -p openjewelcad-cli -- box edit sample.ojcad 2 3 5
cargo run -p openjewelcad-cli -- cylinder new cylinder.ojcad 2 5
cargo run -p openjewelcad-cli -- cone new cone.ojcad 2 5
cargo run -p openjewelcad-cli -- truncated-cone new frustum.ojcad 3 1 4
cargo run -p openjewelcad-cli -- ellipsoid new oval.ojcad 4 3 2
cargo run -p openjewelcad-cli -- pipe new tube.ojcad 3 1.5 4
cargo run -p openjewelcad-cli -- sphere new sphere.ojcad 3
cargo run -p openjewelcad-cli -- torus new ring.ojcad 5 1
cargo run -p openjewelcad-cli -- ring-band new band.ojcad 18.2 1.5 4
cargo run -p openjewelcad-cli -- round-brilliant new stone.ojcad 6 3.6 3.3
cargo run -p openjewelcad-cli -- polyline-curve new profile.ojcad
cargo run -p openjewelcad-cli -- open-polyline-curve new open_path.ojcad
cargo run -p openjewelcad-cli -- open-curve-point open_path.ojcad 1 0 5
cargo run -p openjewelcad-cli -- line-curve new line.ojcad -1 2 2 6
cargo run -p openjewelcad-cli -- arc-curve new arc.ojcad 5 0 90
cargo run -p openjewelcad-cli -- revolved-surface new quarter_turn.ojcad 90
cargo run -p openjewelcad-cli -- bezier-revolved-surface new bezier_quarter.ojcad 90
cargo run -p openjewelcad-cli -- profile-point profile.ojcad 1 6 -5
cargo run -p openjewelcad-cli -- planar-surface from-curve profile.ojcad
cargo run -p openjewelcad-cli -- extruded-polygon from-profile profile.ojcad 2
cargo run -p openjewelcad-cli -- boolean difference sample.ojcad sphere 2 0 0 5 4 1
cargo run -p openjewelcad-cli -- linear-array sample.ojcad 4 0 8 0
cargo run -p openjewelcad-cli -- polar-array sample.ojcad 8 45
cargo run -p openjewelcad-cli -- transform ring.ojcad 1 2 3 0 0 45 1.25
cargo run -p openjewelcad-cli -- inspect sample.ojcad
cargo run -p openjewelcad-cli -- export-stl sample.ojcad sample.stl
cargo run -p openjewelcad-cli -- export-obj sample.ojcad sample.obj
```

To create a local Windows x64 alpha package after installing the prerequisites, run `powershell -ExecutionPolicy Bypass -File .\scripts\Package-Alpha.ps1`. The script builds and verifies the Release configuration, creates a portable ZIP under `dist`, and includes dependency notices. This prepares a package for review; it does not publish a GitHub release.

The first configure builds or restores OCCT and its dependencies and can take a long time.
The Rust desktop editor uses eframe/egui and requires Rust 1.95 or newer. On this Windows machine the optimized editor executable is 6.1 MB; the OCCT kernel and its runtime DLLs are separate. Local development builds search `build/Debug` or `build/Release` automatically for the kernel. Set `OPENJEWELCAD_KERNEL_DLL` to a custom kernel location when needed.

## Project documents

- [Architecture](ARCHITECTURE.md)
- [Development roadmap](DEVELOPMENT_ROADMAP.md)
- [Complete tool inventory and phased implementation plan](TOOL_INVENTORY.md)
- [Technical decisions](TECHNICAL_DECISIONS.md)
- [Contributor and agent instructions](AGENTS.md)

## License

Project-authored code is licensed under the MIT License; see [LICENSE](LICENSE). MIT permits commercial use and resale of copies when the required notices are retained. Third-party components keep their own licenses. OCCT 8.0.1 is under LGPL 2.1 with the Open CASCADE exception; review and include its notices and comply with its requirements before distributing builds.
