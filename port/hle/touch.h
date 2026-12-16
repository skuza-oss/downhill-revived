/* On-screen touch controls (finding 141): the platform-neutral part. Touches in, PS2 pad input
   and an overlay's shapes out; no SDL, no OS, no game memory. The host (port/host/touch_host.c)
   feeds it the touches, the screen's size in mm and the two things read from the game (the
   rider's air flag and whether the race HUD is drawn, HostTouch in host_api.h), calls
   touch_update once per pad read, merges touch_pad's output into player 1's pad and hands the
   shapes to the renderer. Unit tests: port/hle/test_touch.c.

   Two presets: Thumb zones (default; a floating steering stick, PEDAL with flick attacks, HOP,
   BRAKE, SLIDE, and in the air a trick stick under the right thumb) and Classic pad (the PS2 pad
   laid flat). Every touch ends up as plain pad input: no assists, no gameplay change.

   Units: positions and sizes in mm from the screen's top-left corner (x right, y down). Two
   clocks: `now` (ms of wall time, for how a thumb moves) and the game's (race_ms: race time,
   1/60 s fields at any frame rate, stopped while paused, for the game's own windows such as the
   double-tap; vsync: the game's VBLANK count, for presses the game must see). */
#ifndef PORT_TOUCH_H
#define PORT_TOUCH_H

#include <stdint.h>

enum { TOUCH_FINGERS = 10, TOUCH_SHAPES = 512, TOUCH_TEXT = 48 };

enum { TOUCH_THUMB_ZONES, TOUCH_CLASSIC };
enum { TOUCH_LABELS_AUTO, TOUCH_LABELS_ALWAYS, TOUCH_LABELS_OFF };
enum { TOUCH_ATTACK_FLICK, TOUCH_ATTACK_BUTTONS };
/* Button Style (finding 229): Actions shows what each button does (a pedal, fists, a brake ...) with
   a small badge of the pad's name; Symbols shows the PS2 pad's symbols alone (the look before, and
   the default until players have chosen between them). */
enum { TOUCH_STYLE_ACTIONS, TOUCH_STYLE_SYMBOLS };
/* The names on Actions' badges: the PS2 pad's, or the Xbox or Nintendo names in the same places
   when Button Icons (dhd.ini prompts, finding 134) chooses them, so the badges say what the game's
   prompts say. Auto keeps the PS2 names: on a touch screen the game's prompts name a controller
   only while one is in use (finding 227), and the overlay hides then. */
enum { TOUCH_BADGES_PS2, TOUCH_BADGES_XBOX, TOUCH_BADGES_NINTENDO };

/* The controls a layout has (also the editor's and dhd.ini touch_layout's names). */
enum {
    TC_PEDAL, TC_HOP, TC_BRAKE, TC_SLIDE, TC_SQUARE, TC_CIRCLE,     /* Thumb zones (◻ ○: Buttons mode) */
    TC_CAMERA, TC_PAUSE,                                            /* both presets' top buttons */
    TC_CROSS, TC_TRIANGLE, TC_CSQUARE, TC_CCIRCLE, TC_PLUS_LEFT, TC_PLUS_RIGHT,  /* Classic */
    TC_L1, TC_L2, TC_L1L2, TC_R1, TC_R2, TC_R1R2,                   /* Classic's shoulders, one button each (finding 283) */
    TC_L3, TC_R3,
    TC_STICK,                                                       /* the steering stick's home */
    TC_TRICK,                                                       /* the trick stick's faint spot */
    TC_DPAD,                                                        /* extra digital pad beside the stick (289) */
    TC_COUNT
};

typedef struct {
    float dx, dy;    /* mm from the preset's place */
    float size;      /* times the preset's size (1 = as designed; TOUCH_SIZE_MIN to TOUCH_SIZE_MAX) */
    int hidden;      /* the layout editor's HIDE (finding 283): not drawn, takes no touch; never Pause or the
                        steering stick (touch_hideable) */
} TouchEdit;

/* A control's own size in the layout editor (finding 226): 25 % to 600 %, where the screen holds it. */
#define TOUCH_SIZE_MIN 0.25f
#define TOUCH_SIZE_MAX 6.0f
/* A screen whose short side is this long or longer (mm) is a tablet's: the tablet defaults
   (finding 226: a larger base size, the clusters nearer where two thumbs hold it, Pause and SKIP
   under the thumbs). Phones end near 78 mm, the smallest tablets start near 94 mm. */
#define TOUCH_TABLET_MM 90.0f
#define TOUCH_TABLET_SCALE 1.25f

enum { TOUCH_NO_DPAD, TOUCH_DPAD_ONLY, TOUCH_DPAD_BOTH };

/* The player's settings (dhd.ini touch_*, the TOUCH CONTROLS pages). */
typedef struct {
    int preset;           /* TOUCH_THUMB_ZONES / TOUCH_CLASSIC */
    int left_handed;      /* Hand: Left mirrors both presets and the HUD */
    int tilt;             /* Steer with: 0 stick, 1 tilt */
    int dpad;             /* TOUCH_NO_DPAD, TOUCH_DPAD_ONLY (214) or TOUCH_DPAD_BOTH (289) */
    int size;             /* percent; 0: the height rule's own (100% capped) */
    int opacity;          /* percent */
    int stick_fixed;      /* Stick: 0 floating, 1 fixed */
    int stick_range;      /* mm */
    int trick_size;       /* mm */
    int labels;           /* TOUCH_LABELS_* */
    int attacks;          /* TOUCH_ATTACK_* */
    int style;            /* TOUCH_STYLE_* */
    int badges;           /* TOUCH_BADGES_* */
    int vibration;
    int show_with_pad;    /* With a controller: 0 hide, 1 show */
    int tilt_strength;    /* percent */
    float tilt_centre;    /* the tilt's zero, degrees */
    unsigned hints_shown; /* TOUCH_HINT_* bits already shown (Show hints again clears them) */
    int hud_moved;        /* 1: the HUD moves out of the controls' way (the HUD hook); 0: the fallback layout */
    int air_wait_ms;      /* 150, or 33 when the air flag is steady (check 6) */
    TouchEdit edit[2][TC_COUNT];  /* per preset */
    int legacy[2];        /* per preset: its edits were saved by 0.8.0 or before (no "layout=2" in
                             touch_edits), so it keeps 0.8.0's places on every screen: an update
                             never moves a player's layout (finding 226) */
} TouchSettings;

void touch_settings_default(TouchSettings *s);
/* dhd.ini touch_edits: "preset.control=dx,dy,size;..." and back (out: at least 1024 bytes); a
   preset laid out on the current places also has "preset.layout=2" (older readers skip it). A hidden
   control's entry ends ",hide" (older readers read the three numbers and skip the rest). Classic's
   combined shoulder bars before finding 283 ("classic.lbar", "classic.rbar") load as their three
   buttons each, moved and sized as the bar was. */
void touch_layout_parse(TouchSettings *s, const char *text);
void touch_layout_format(const TouchSettings *s, char *out, int size);

/* The screen: its size and the strips nothing dragged may start in (Android's system gesture
   insets), and the camera cutout to keep clear, all in mm. */
typedef struct {
    float width, height;
    float strip_left, strip_right, strip_top, strip_bottom;
    float cut_x0, cut_y0, cut_x1, cut_y1;   /* the cutout (empty: x1 <= x0) */
} TouchScreen;

/* What the game says each field (port/hle/pad.c through HostTouch, host_api.h). */
typedef struct {
    int race_hud;        /* the race HUD was drawn (the HUD hook): the race is on screen */
    int flyover;         /* the camera's flight over the track plays: START skips it (finding 209) */
    int movie;           /* a movie plays: START skips it (finding 214); the SKIP button serves both */
    int replay;          /* a race's replay: START opens its menu (RE-START, SAVE, QUIT, CONTINUE) */
    int attract;         /* the title's attract demo: any button ends it */
    int air;             /* player 1's rider is in the air (rider +0x4564, finding 141) */
    int online;          /* an online race (no pause: the panel) */
    int clock_moving;    /* the race clock advanced within the last 1.5 fields' time: at a high rate
                            most updates advance no whole field (finding 218) */
    int menu_up;         /* a game popup is up: in a replay, its menu (finding 218) */
    int pause_row[3];    /* the game's pause menu: RESUME, RE-START, QUIT's rows (-1: none) */
    int front_end;       /* no race's loop runs: a pause (and its menu) is over, QUIT taken (finding 274) */
    double race_ms;     /* race time, ms (fields * 1000/60), stopped while paused */
    uint32_t vsync;      /* the game's VBLANKs so far */
    int fps;             /* the game's VBLANKs a second (60, or the high rate) */
} TouchGame;

/* One shape of the overlay (the renderer draws them in order, port/render/src/present/touch.rs). */
enum {
    TS_DISC,       /* filled circle with a two-tone rim: x,y centre, a radius */
    TS_RING,       /* circle outline: a radius, b width */
    TS_RECT,       /* rounded rectangle: x,y centre, a,b half sizes, c corner radius */
    TS_SECTOR,     /* annulus piece: a inner, b outer radius, c start, d end angle (radians, y up) */
    TS_CROSS, TS_CIRCLE, TS_TRIANGLE, TS_SQUARE,   /* the PS2 symbols: a radius */
    TS_CHEVRON,    /* ‹ (c = pi) or › (c = 0): a size */
    TS_CHAR,       /* one character of the 8x8 font: a its height, c the character */
    TS_STRIPES,    /* the editor's no-start strips: a rectangle with stripes (a,b half sizes) */
    TS_ICON        /* an action picture (finding 229): a half its size, b -1 mirrored, c the TI_* */
};
/* The action pictures, in port/render/src/present/touch_icons.txt's order (its shader's ids). */
enum { TI_PEDAL, TI_FIST, TI_BRAKE, TI_HOP, TI_SLIDE, TI_SPRINT, TI_STAR, TI_HAND, TI_BOOT, TI_WRAP,
       TI_CAMERA, TI_PAUSE, TI_BAR, TI_LINK, TI_COUNT };
typedef struct {
    int kind;
    float x, y, a, b, c, d;
    uint32_t fill, line;   /* 0xRRGGBBAA */
} TouchShape;

/* Vibration asked for (the host's motor): TOUCH_BUZZ_*. */
enum { TOUCH_BUZZ_NONE, TOUCH_BUZZ_TICK, TOUCH_BUZZ_DOUBLE, TOUCH_BUZZ_STRONG };
/* Commands to the game's side (HostTouch.leave_race ...). */
enum { TOUCH_ASK_NONE, TOUCH_ASK_LEAVE_RACE = 1 };
/* Hints, each shown once (TouchSettings.hints_shown). */
enum { TOUCH_HINT_PEDAL = 1, TOUCH_HINT_ATTACK = 2, TOUCH_HINT_HOP = 4, TOUCH_HINT_SPRINT = 8,
       TOUCH_HINT_SLIDE = 16, TOUCH_HINT_TRICK = 32 };

typedef struct Touch Touch;
Touch *touch_new(void);
void touch_free(Touch *t);
void touch_configure(Touch *t, const TouchSettings *s, const TouchScreen *screen);
const TouchSettings *touch_settings(const Touch *t);

/* Input. id: the finger (any number, unique while down); x, y in mm; now in ms. */
void touch_down(Touch *t, long long id, float x, float y, double now);
void touch_move(Touch *t, long long id, float x, float y, double now);
void touch_up(Touch *t, long long id, float x, float y, double now);
void touch_cancel_all(Touch *t, double now);   /* the window lost the touches (focus, background) */
void touch_back(Touch *t, double now);         /* Android's Back */
void touch_pad_used(Touch *t, double now);     /* a controller or the keyboard moved: hide (setting) */
void touch_pad_lost(Touch *t, double now);     /* the controller went away mid-race: show, pause offline */
/* The phone's roll (tilt steering); known 0: no reading yet, or no sensor (the stick keeps steering). */
void touch_tilt(Touch *t, int known, float degrees);
void touch_open_editor(Touch *t);              /* TOUCH CONTROLS > Edit layout */
/* The editor alone (the launcher's "Edit the touch layout", DHD_TOUCH_EDITOR): over a plain
   background instead of the game's picture; Done or Back closes it as usual. */
void touch_open_editor_alone(Touch *t);
int touch_editor_open(const Touch *t);
int touch_tablet(const Touch *t);              /* laid out with the tablet defaults */
/* A control the layout editor's HIDE may hide: every one but Pause and steering controls (the player
   would be locked out) and the pieces that go with another (the trick stick's spot, Classic's +
   spots: they hide with ✕ and their own face button). */
int touch_hideable(int control);
/* A control's name in dhd.ini's touch_edits ("l1", "r1r2", "pause" ...; NULL past the last). */
const char *touch_control_name(int control);

/* The host's queue between its input thread and the game's field (no lock here: the host holds
   its own). It never loses what ends a press: a finger's moves are merged (the latest kept) once
   the moves have filled their part, so ups, cancels, Back and a controller's loss always find a
   place; a finger with no queued move keeps its latest one (a reserve place if need be: a thumb
   pressed in a stall and held still must still steer); if even that part fills (a long stall
   full of taps), the queue becomes one cancel of every finger, with the Backs and controller
   losses kept after it. */
enum { TOUCH_EV_DOWN, TOUCH_EV_MOVE, TOUCH_EV_UP, TOUCH_EV_CANCEL, TOUCH_EV_BACK, TOUCH_EV_PAD_USED, TOUCH_EV_PAD_LOST };
typedef struct { int kind; long long id; float x, y; double ms; } TouchEvent;   /* x, y: the host's units */
enum { TOUCH_QUEUE = 256, TOUCH_QUEUE_RESERVE = 32 };   /* the last RESERVE places: no controller use, a move only as its finger's one queued move */
typedef struct {
    TouchEvent ev[TOUCH_QUEUE];
    int count;
    int merged, cancelled;   /* moves merged, queues turned into a cancel (since the host last looked) */
} TouchQueue;
void touch_queue_push(TouchQueue *q, int kind, long long id, float x, float y, double ms);
/* One queued event into the rules (x, y in mm). */
void touch_event(Touch *t, const TouchEvent *e, float x, float y);

/* Once per pad read: the game's state, then the pad. */
void touch_update(Touch *t, const TouchGame *game, double now);
/* The pad input the touches make now (merged into player 1's: buttons or-ed, sticks where moved). */
void touch_pad(const Touch *t, uint16_t *buttons, uint8_t *left_x, uint8_t *left_y, uint8_t *right_x, uint8_t *right_y);

/* Outputs since the last call, then cleared. */
int touch_take_buzz(Touch *t);
/* The camera button's step (finding 277): 1 once when a camera tap asks for the next view; the host
   passes it to the core (HostTouch.camera_step), whose camera alone takes it. */
int touch_take_camera_step(Touch *t);
int touch_take_ask(Touch *t);
/* Saved settings that changed since the last call: TOUCH_SAVED_* bits (0 none) and a copy in *out.
   Hints shown change touch_hints only; the layout (touch_edits) changes only when the layout
   editor saved (Done or Back). Until then *out carries the layout as it was loaded, never one the
   steering rescue changed for this run (finding 229), so a host may write it back unchanged. */
enum { TOUCH_SAVED_HINTS = 1, TOUCH_SAVED_LAYOUT = 2 };
int touch_take_saved(Touch *t, TouchSettings *out);
/* A line for the host's log, once (NULL: none): a loaded layout that left no room to steer and the
   controls shown at their default places for it (finding 229). */
const char *touch_take_note(Touch *t);

/* State the host passes on. */
int touch_visible(const Touch *t);       /* the overlay is drawn (the race HUD, or the editor) */
int touch_hud_mode(const Touch *t);      /* 0 the game's HUD; 1 moved (right hand), 2 moved (left hand) */
int touch_owns_touches(const Touch *t);  /* touches are the overlay's (no menu mouse from them) */
int touch_freeze(const Touch *t);        /* the trick-stick hint holds the game */

/* A control shows its air picture (Button Style Actions, finding 229): the rider has been in the air
   for the air wait (on the ground again for TOUCH_GROUND_MS), and the control was not held down
   when that changed (a held control keeps its picture until it is let go). */
enum { TOUCH_GROUND_MS = 120 };
int touch_air_picture(const Touch *t, int control);

/* The overlay's shapes, mm; returns the count. */
int touch_shapes(const Touch *t, TouchShape *out, int max);

/* ---- pieces the tests reach (and the editor uses) ---- */
float touch_height_scale(float screen_height, int preset);  /* s before the Size setting: may pass 1 */
float touch_button_scale(float s);                          /* 1.2 s - 0.2 */
/* The trick stick's buttons for one 8-way sector (0 = →, counting anticlockwise). */
uint16_t touch_sector_buttons(int sector);
const char *touch_trick_name(uint16_t buttons);             /* NULL: no tabled trick */
/* Where a panel's button is (its centre, mm): the pause rows (Resume, Restart race, Quit race,
   Controls, Bail out, Codes), the question (No, Yes), the online panel (Close, Bail out, Leave race),
   the editor's bar (Ground, Air, -, +, Undo, Redo, Hide, Reset, Done), the pause rows' CODES page (Up, Down, Left,
   Right, Triangle, Circle, Cross, Square, Clear, Back, Enter; finding 189). 0 if there is no such
   button. */
enum { TOUCH_TARGET_PAUSE, TOUCH_TARGET_CONFIRM, TOUCH_TARGET_PANEL, TOUCH_TARGET_EDITOR, TOUCH_TARGET_CODES,
       TOUCH_TARGET_SKIP /* the flight over the track's SKIP button, index 0 (finding 209) */,
       TOUCH_TARGET_DPAD /* the D-pad's arms: up, down, left, right (finding 214); 0 unless it steers */ };
int touch_target(const Touch *t, int kind, int index, float *x, float *y);
/* The layout editor's bar button b (as TOUCH_TARGET_EDITOR counts them): its centre and half sizes, mm;
   0 when the editor is shut. */
int touch_editor_button(const Touch *t, int b, float *x, float *y, float *hw, float *hh);
/* Where a control sits now (centre and radius, mm); 0 if the layout has none, or it is hidden (only
   the editor's HIDE mode, where hidden controls show as ghosts to tap, gives a hidden one). */
int touch_control(const Touch *t, int control, float *x, float *y, float *r);
/* The same control's half sizes (a box's width and height; a round control's radius twice). */
int touch_control_size(const Touch *t, int control, float *half_w, float *half_h);
/* While the game's own pause menu has the taps (the rows' MORE, finding 274): the spot the overlay
   keeps (its Pause button's touch area, mm, centre and half sizes); the host keeps that spot's
   mouse from the menus. 0: none. */
int touch_menu_keeps(const Touch *t, float *x, float *y, float *half_w, float *half_h);
/* The host's mouse events and that spot: 1 when the event is the overlay's (the menus never see it).
   in: the event is on the spot; owned: the overlay takes every touch now; *pressed: the host's latch,
   a press that began on the spot (its moves and release are the overlay's too). A release or a
   cancelled touch (TOUCH_MOUSE_CANCEL) ends the latch whoever owns the touches by then. */
enum { TOUCH_MOUSE_MOVE, TOUCH_MOUSE_DOWN, TOUCH_MOUSE_UP, TOUCH_MOUSE_CANCEL };
int touch_kept_mouse(int *pressed, int kind, int in, int owned);

#endif
