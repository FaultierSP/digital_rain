use once_cell::sync::Lazy;
use std::collections::HashSet;
use std::sync::{Arc,RwLock};
use std::time::Duration;
use rand::RngExt; // verify: rand 0.10 renamed the old `Rng` extension trait to `RngExt`
use bevy::prelude::*;
use bevy::color::Alpha;
use bevy::window::{PrimaryWindow,WindowMode,MonitorSelection,Window,WindowResolution,WindowPlugin};
use bevy::input::ButtonInput;
use bevy::time::common_conditions::on_timer;

const DEFAULT_SCREEN_WIDTH: u32 = 800;
const DEFAULT_SCREEN_HEIGHT: u32 = 600;
const AMOUNT_OF_COLUMNS: u16 = 60;
const FONT_FILE : &str = "NotoSansJP-SemiBold.ttf";
const MONITORING_WINDOW_SIZE_FREQUENCY_IN_HZ: f64 = 1.0;
const MAXIMUM_AMOUNT_OF_CHARACTERS: u16 = 2000;
//Share of the maximum the spawn rate aims for. The headroom keeps the hard cap from causing spawn waves.
const TARGET_FILL_RATIO: f32 = 0.9;
//Time in milliseconds
const DROPLETS_MOVE_PERIOD: u64 = 90; //90
const ROUGH_LENGTH_OF_A_DROPLET: i16 = 15;
const DROPLETS_LENGTH_DEVIATION: i16 = 4; //Don't declare this value to be greater or equal than ROUGH_LENGTH_OF_A_DROPLET / 2
const DROPLETS_FADE_PER_SECOND: f32 = 1.8; //Alpha value decrease per second (1.8 = fully faded after ~0.55 s)
//How many random cells are tried before giving up on spawning a droplet in this frame
const FREE_CELL_SEARCH_ATTEMPTS: u32 = 50;
//Colors, channels in the range 0.0..=1.0
const HEAD_COLOR: Color = Color::srgba(0.8, 1.0, 0.8, 1.0);
const TRAIL_COLOR: Color = Color::srgba(0.0, 1.0, 0.0, 1.0);

//Window size in logical pixels, the same unit the 2D camera uses
static WINDOW_WIDTH: Lazy<Arc<RwLock<f32>>> = Lazy::new(|| Arc::new(RwLock::new(0.0)));
static WINDOW_HEIGHT: Lazy<Arc<RwLock<f32>>> = Lazy::new(|| Arc::new(RwLock::new(0.0)));
static CELL_DIMENSION: Lazy<Arc<RwLock<f32>>> = Lazy::new(|| Arc::new(RwLock::new(0.0)));
static AMOUNT_OF_ROWS: Lazy<Arc<RwLock<u16>>> = Lazy::new(|| Arc::new(RwLock::new(0)));
static CHARACTERS_COUNTER: Lazy<Arc<RwLock<u64>>> = Lazy::new(|| Arc::new(RwLock::new(0)));

#[derive(Component)]
struct Character {
    column: u16,
    row: u16,
    is_in_the_trail: bool,
    remaining_spawns: u8,
}

//Accumulates elapsed time so that more than one droplet can be spawned per frame
#[derive(Resource, Default)]
struct SpawnAccumulator(f32);

//Replaces the former static TEXT_STYLE. The font size follows the cell dimension.
#[derive(Resource, Default)]
struct FontSettings {
    font: Handle<Font>,
    font_size: f32,
}

fn main() {
    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "Digital Rain".to_string(),
                resolution: WindowResolution::new(DEFAULT_SCREEN_WIDTH, DEFAULT_SCREEN_HEIGHT),
                ..Default::default()
            }),
            ..Default::default()
        }))
        .init_resource::<SpawnAccumulator>()
        .init_resource::<FontSettings>()
        .add_systems(Startup,setup)
        .add_systems(FixedUpdate, monitor_window_size)
        .add_systems(Update, toggle_fullscreen)
        .add_systems(Update, spawn_droplet)
        .add_systems(Update, move_droplets.run_if(on_timer(Duration::from_millis(DROPLETS_MOVE_PERIOD))))
        .insert_resource(Time::<Fixed>::from_hz(MONITORING_WINDOW_SIZE_FREQUENCY_IN_HZ))
        .add_systems(Update, fade_droplets)
        .run();
}

fn setup(
    window: Single<&Window, With<PrimaryWindow>>,
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    mut font_settings: ResMut<FontSettings>,
    droplets_query: Query<Entity, With<Character>>,
) {
    commands.spawn(Camera2d);

    font_settings.font = asset_server.load(FONT_FILE);
    font_settings.font_size = 100.0;

    apply_window_size(&window, commands, droplets_query, &mut font_settings);
}

fn reset_screen(commands: Commands, droplets_query: Query<Entity, With<Character>>, font_settings: &mut FontSettings) {
    let cell_dimension = *WINDOW_WIDTH.read().unwrap() / AMOUNT_OF_COLUMNS as f32;

    *CELL_DIMENSION.write().unwrap() = cell_dimension;
    //Rounded up so that a partially visible last row is filled as well
    *AMOUNT_OF_ROWS.write().unwrap() = (*WINDOW_HEIGHT.read().unwrap() / cell_dimension).ceil() as u16;
    font_settings.font_size = cell_dimension;

    despawn_droplets(commands,droplets_query);
}

fn monitor_window_size(
    window: Single<&Window, With<PrimaryWindow>>,
    commands: Commands,
    droplets_query: Query<Entity, With<Character>>,
    mut font_settings: ResMut<FontSettings>,
) {
    apply_window_size(&window, commands, droplets_query, &mut font_settings);
    //info!("Current amount of characters: {}", *CHARACTERS_COUNTER.read().unwrap());
}

//Shared by setup and monitor_window_size (systems with Single<> can't be called like plain functions anymore)
fn apply_window_size(
    window: &Window,
    commands: Commands,
    droplets_query: Query<Entity, With<Character>>,
    font_settings: &mut FontSettings,
) {
    let width = window.width();
    let height = window.height();
    let mut size_changed = false;

    if width != *WINDOW_WIDTH.read().unwrap() {
        *WINDOW_WIDTH.write().unwrap() = width;
        size_changed = true;
    }

    if height != *WINDOW_HEIGHT.read().unwrap() {
        *WINDOW_HEIGHT.write().unwrap() = height;
        size_changed = true;
    }

    if size_changed {
        reset_screen(commands,droplets_query,font_settings);
    }
}

fn toggle_fullscreen(
    mut window: Single<&mut Window, With<PrimaryWindow>>,
    keyboard_input: Res<ButtonInput<KeyCode>>,
) {
    if keyboard_input.just_pressed(KeyCode::F11) {
        //Borderless instead of exclusive: no video mode switch, behaves the same on Wayland/X11/Windows
        if matches!(window.mode, WindowMode::Windowed) {
            window.mode = WindowMode::BorderlessFullscreen(MonitorSelection::Current);
        } else {
            window.mode = WindowMode::Windowed;
        }
    }
}

//Lifetime of a single character in seconds: one move period as the head plus the fade-out in the trail.
//The fade is time-based, so this does not depend on the framerate.
fn estimate_character_lifetime_in_seconds() -> f32 {
    let head_phase = DROPLETS_MOVE_PERIOD as f32 / 1000.0;
    let fade_phase = 1.0 / DROPLETS_FADE_PER_SECOND;
    head_phase + fade_phase
}

//Little's law: characters on screen = droplets per second * characters per droplet * lifetime of a character.
//Solved for the droplets per second, this gives a steady state that does not fill up and drain in waves.
fn get_spawn_rate_in_droplets_per_second() -> f32 {
    let target_amount_of_characters = MAXIMUM_AMOUNT_OF_CHARACTERS as f32 * TARGET_FILL_RATIO;
    let average_droplet_length = ROUGH_LENGTH_OF_A_DROPLET as f32;
    target_amount_of_characters / (average_droplet_length * estimate_character_lifetime_in_seconds())
}

fn spawn_droplet(
    mut commands: Commands,
    query_character: Query<&Character>,
    time: Res<Time>,
    font_settings: Res<FontSettings>,
    mut accumulator: ResMut<SpawnAccumulator>,
) {
    //Spawn at a constant rate derived from the cap, using accumulated time so more than one droplet can start per frame.
    accumulator.0 += time.delta_secs() * get_spawn_rate_in_droplets_per_second();
    let droplets_to_spawn = accumulator.0 as u32;
    accumulator.0 -= droplets_to_spawn as f32;

    if droplets_to_spawn == 0 {
        return;
    }

    let amount_of_rows = *AMOUNT_OF_ROWS.read().unwrap();
    if amount_of_rows == 0 {
        //random_range(0..0) would panic (e.g. minimized window)
        return;
    }

    //Build the set of occupied cells once per frame instead of iterating all characters per attempt
    let mut occupied_cells: HashSet<(u16, u16)> = query_character
        .iter()
        .map(|character| (character.column, character.row))
        .collect();

    let mut thread_rng = rand::rng();

    for _ in 0..droplets_to_spawn {
        //Hard safety net: never start a droplet if the maximum amount of characters has been reached
        if *CHARACTERS_COUNTER.read().unwrap() >= MAXIMUM_AMOUNT_OF_CHARACTERS as u64 {
            //Don't build up a backlog while at the cap
            accumulator.0 = 0.0;
            return;
        }

        let Some((column_index, row_index)) =
            get_coordinates_of_a_free_cell(&occupied_cells, amount_of_rows, &mut thread_rng)
        else {
            return;
        };
        occupied_cells.insert((column_index, row_index));

        let length_deviation = thread_rng.random_range(-DROPLETS_LENGTH_DEVIATION..DROPLETS_LENGTH_DEVIATION);
        let length_of_the_droplet = ROUGH_LENGTH_OF_A_DROPLET + length_deviation;

        spawn_character(&mut commands, &font_settings, column_index, row_index, length_of_the_droplet as u8);
    }
}

fn move_droplets(
    mut commands: Commands,
    font_settings: Res<FontSettings>,
    mut droplets_query: Query<(&mut Character, &mut TextColor)>,
) {
    let amount_of_rows = *AMOUNT_OF_ROWS.read().unwrap();

    for (mut character, mut text_color) in droplets_query.iter_mut() {
        if !character.is_in_the_trail {
            let next_row = character.row + 1;

            //Characters below the window would be invisible but still count towards the maximum
            if character.remaining_spawns > 0 && next_row < amount_of_rows {
                spawn_character(&mut commands, &font_settings, character.column, next_row, character.remaining_spawns - 1);
                character.remaining_spawns -= 1;
            }

            character.is_in_the_trail = true;
            text_color.0 = TRAIL_COLOR;
        }
    }
}

fn fade_droplets(
    mut commands: Commands,
    time: Res<Time>,
    mut droplets_query: Query<(Entity, &mut TextColor, &Character)>,
) {
    let fade_step = DROPLETS_FADE_PER_SECOND * time.delta_secs();

    for (entity, mut text_color, character) in droplets_query.iter_mut() {
        if character.is_in_the_trail {
            if text_color.0.is_fully_transparent() {
                commands.entity(entity).despawn();

                decrease_characters_counter_by_one();
            } else {
                let current_opacity = text_color.0.alpha();

                text_color.0.set_alpha((current_opacity - fade_step).max(0.0));
            }
        }
    }
}

fn spawn_character(
    commands: &mut Commands,
    font_settings: &FontSettings,
    column: u16,
    row: u16,
    remaining_spawns: u8
) {
    commands.spawn((
        Text2d::new(get_random_char().to_string()),
        TextFont {
            font: font_settings.font.clone().into(),
            font_size: FontSize::Px(font_settings.font_size),
            ..default()
        },
        TextColor(HEAD_COLOR),
        Transform {
            translation: Vec3::new(translate_column_to_x(column),translate_row_to_y(row), 0.0),
            scale: Vec3::new(-1.0, 1.0, 1.0),
            ..Default::default()
        },
        Character {
            column: column,
            row: row,
            is_in_the_trail: false,
            remaining_spawns: remaining_spawns,
        },
    ));

    increase_characters_counter_by_one();
}

fn increase_characters_counter_by_one() {
    //Always count every spawned character. The cap is enforced in spawn_droplet only;
    //clamping here made the counter drift below the real amount of entities.
    *CHARACTERS_COUNTER.write().unwrap() += 1;
}

fn decrease_characters_counter_by_one() {
    let mut counter = CHARACTERS_COUNTER.write().unwrap();

    if *counter > 0 {
        *counter -= 1;
    }
}

fn despawn_droplets(mut commands: Commands, query: Query<Entity, With<Character>>) {
    for entity in query.iter() {
        commands.entity(entity).despawn();
    }

    *CHARACTERS_COUNTER.write().unwrap() = 0;
}

fn get_coordinates_of_a_free_cell(
    occupied_cells: &HashSet<(u16, u16)>,
    amount_of_rows: u16,
    thread_rng: &mut rand::rngs::ThreadRng,
) -> Option<(u16, u16)> {
    //Bounded number of attempts instead of an endless loop when the grid is (nearly) full
    (0..FREE_CELL_SEARCH_ATTEMPTS).find_map(|_| {
        let cell = (
            thread_rng.random_range(0..AMOUNT_OF_COLUMNS),
            thread_rng.random_range(0..amount_of_rows),
        );
        (!occupied_cells.contains(&cell)).then_some(cell)
    })
}

fn translate_column_to_x(column: u16) -> f32 {
    let cell_dimension = *CELL_DIMENSION.read().unwrap();
    column as f32 * cell_dimension - *WINDOW_WIDTH.read().unwrap() / 2.0 + cell_dimension / 2.0
}

fn translate_row_to_y(row: u16) -> f32 {
    let cell_dimension = *CELL_DIMENSION.read().unwrap();
    *WINDOW_HEIGHT.read().unwrap() / 2.0 - row as f32 * cell_dimension - cell_dimension / 2.0
}

fn get_random_char() -> char {
    let mut thread_rng = rand::rng();

    //50 % digits, 50 % Katakana block (U+30A0..=U+30FF), all of which are valid scalar values
    if thread_rng.random_bool(0.5) {
        char::from_digit(thread_rng.random_range(0..10), 10).unwrap()
    } else {
        char::from_u32(thread_rng.random_range(0x30A0..=0x30FF)).unwrap()
    }
}
