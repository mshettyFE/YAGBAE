// YAGBAE Blocks: a small, original falling-block puzzle for the GBA, written for the YAGBAE
// emulator's demo page. It plays itself (attract mode) until Start is pressed.
//
// Controls: Left/Right move, Down soft drop, Up hard drop, A/B rotate, L/R hold, Start pause.
//
// Shows off: four tiled backgrounds, sprites, alpha blending (panels and the ghost piece),
// scrolling, palette animation, VBlank IRQ + BIOS VBlankIntrWait, and the PSG sound channels.

#include <stdint.h>

typedef uint8_t u8;
typedef uint16_t u16;
typedef uint32_t u32;
typedef int32_t s32;
typedef int8_t s8;

#define REG16(a) (*(volatile u16 *)(a))
#define DISPCNT REG16(0x04000000)
#define DISPSTAT REG16(0x04000004)
#define BGCNT(n) REG16(0x04000008 + 2 * (n))
#define BGHOFS(n) REG16(0x04000010 + 4 * (n))
#define BGVOFS(n) REG16(0x04000012 + 4 * (n))
#define BLDCNT REG16(0x04000050)
#define BLDALPHA REG16(0x04000052)
#define SND1SWEEP REG16(0x04000060)
#define SND1ENV REG16(0x04000062)
#define SND1FREQ REG16(0x04000064)
#define SND2ENV REG16(0x04000068)
#define SND2FREQ REG16(0x0400006C)
#define SND4ENV REG16(0x04000078)
#define SND4FREQ REG16(0x0400007C)
#define SNDCNT_L REG16(0x04000080)
#define SNDCNT_H REG16(0x04000082)
#define SNDCNT_X REG16(0x04000084)
#define KEYINPUT REG16(0x04000130)
#define IE REG16(0x04000200)
#define IME REG16(0x04000208)
#define BIOS_IRQ_VECTOR (*(volatile u32 *)0x03007FFC)

#define PAL_BG ((volatile u16 *)0x05000000)
#define PAL_OBJ ((volatile u16 *)0x05000200)
#define CHARBLOCK(n) ((volatile u32 *)(0x06000000 + (n) * 0x4000))
#define SCREENBLOCK(n) ((volatile u16 *)(0x06000000 + (n) * 0x800))
#define OBJ_TILES ((volatile u32 *)0x06010000)
#define OAM ((volatile u16 *)0x07000000)

#define RGB(r, g, b) ((u16)((r) | ((g) << 5) | ((b) << 10)))

enum { K_A = 1, K_B = 2, K_SELECT = 4, K_START = 8, K_RIGHT = 16, K_LEFT = 32,
       K_UP = 64, K_DOWN = 128, K_R = 256, K_L = 512 };

// Screenblocks: BG0 field+HUD, BG1 panels, BG2 animated backdrop, BG3 overlay text.
enum { SBB_OVERLAY = 28, SBB_BACK = 29, SBB_PANEL = 30, SBB_FIELD = 31 };
// BG tiles in charblock 0. Font tiles sit at their ASCII code (32..95); boxed font at +64.
enum { T_EMPTY = 0, T_BLOCK = 1, T_WALL = 2, T_PANEL = 3, T_WELL = 4, T_BOX = 64 };
// Palette banks.
enum { PB_TEXT = 0, PB_PANEL = 8, PB_FLASH = 9, PB_BACK = 10, PB_WELL = 11, PB_GREY = 12,
       PB_ACCENT = 14 };

#define W 10
#define H 22 // two hidden rows on top
#define FIELD_COL 10

extern void irq_handler(void);

// GCC may emit calls to these for struct copies and clears, even freestanding.
void *memset(void *d, int c, unsigned n) {
    u8 *p = d;
    while (n--) *p++ = (u8)c;
    return d;
}
void *memcpy(void *d, const void *s, unsigned n) {
    u8 *p = d;
    const u8 *q = s;
    while (n--) *p++ = *q++;
    return d;
}

// ---------------------------------------------------------------------------------------------
// Data

static const u16 SHAPES[7][4] = {
    {0x0F00, 0x2222, 0x00F0, 0x4444}, // I
    {0x6600, 0x6600, 0x6600, 0x6600}, // O
    {0x4E00, 0x4640, 0x0E40, 0x4C40}, // T
    {0x6C00, 0x4620, 0x06C0, 0x8C40}, // S
    {0xC600, 0x2640, 0x0C60, 0x4C80}, // Z
    {0x8E00, 0x6440, 0x0E20, 0x44C0}, // J
    {0x2E00, 0x4460, 0x0E80, 0xC440}, // L
};

static const u16 PIECE_COLOR[7] = {
    RGB(6, 24, 28), RGB(30, 24, 6), RGB(22, 10, 28), RGB(10, 26, 12),
    RGB(30, 9, 11), RGB(8, 13, 30), RGB(30, 16, 5),
};

static const u8 GRAVITY[] = {48, 40, 34, 28, 23, 18, 14, 11, 8, 6, 5, 4, 4, 3, 3, 3, 2, 2, 2, 2, 1};

static const char BLOCK_TILE[] =
    "22222223"
    "24111113"
    "21111113"
    "21111113"
    "21111113"
    "21111113"
    "21111113"
    "33333333";
static const char GHOST_TILE[] =
    "22222222"
    "2......2"
    "2......2"
    "2......2"
    "2......2"
    "2......2"
    "2......2"
    "22222222";
static const char WALL_TILE[] =
    "56666665"
    "56666665"
    "56666665"
    "56666665"
    "56666665"
    "56666665"
    "56666665"
    "55555555";
static const char WELL_TILE[] =
    "21111111"
    "11111111"
    "11111111"
    "11111111"
    "11111111"
    "11111111"
    "11111111"
    "11111111";

typedef struct {
    char c;
    u8 rows[7];
} Glyph;

// A plain 5x7 font, drawn for this demo.
static const Glyph FONT[] = {
    {'0', {0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E}},
    {'1', {0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E}},
    {'2', {0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F}},
    {'3', {0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E}},
    {'4', {0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02}},
    {'5', {0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E}},
    {'6', {0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E}},
    {'7', {0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08}},
    {'8', {0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E}},
    {'9', {0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C}},
    {'A', {0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11}},
    {'B', {0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E}},
    {'C', {0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E}},
    {'D', {0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C}},
    {'E', {0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F}},
    {'F', {0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10}},
    {'G', {0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F}},
    {'H', {0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11}},
    {'I', {0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E}},
    {'J', {0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C}},
    {'K', {0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11}},
    {'L', {0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F}},
    {'M', {0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11}},
    {'N', {0x11, 0x11, 0x19, 0x15, 0x13, 0x11, 0x11}},
    {'O', {0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E}},
    {'P', {0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10}},
    {'Q', {0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D}},
    {'R', {0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11}},
    {'S', {0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E}},
    {'T', {0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04}},
    {'U', {0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E}},
    {'V', {0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04}},
    {'W', {0x11, 0x11, 0x11, 0x15, 0x15, 0x15, 0x0A}},
    {'X', {0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11}},
    {'Y', {0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04}},
    {'Z', {0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F}},
    {':', {0x00, 0x0C, 0x0C, 0x00, 0x0C, 0x0C, 0x00}},
    {'-', {0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00}},
    {'!', {0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04}},
    {'.', {0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C}},
    {'/', {0x01, 0x02, 0x02, 0x04, 0x08, 0x08, 0x10}},
};

// ---------------------------------------------------------------------------------------------
// State

enum { M_DEMO, M_PLAY, M_PAUSE, M_OVER };

typedef struct {
    s32 dx;
    u8 rot_cw, rot_ccw, soft, hard, hold;
} Input;

static u8 field[H][W];
static u8 full_row[H];
static u16 oam_buf[128 * 4];
static int nspr;

static int mode, over_from_demo, over_timer;
static u32 frame, rng;
static u16 keys, prev_keys, pressed;
static int das_dir, das_timer;

static int active, pt, pr, px, py;
static int hold_piece, hold_used;
static int next_q[3];
static u8 bag[7];
static int bag_n;
static int grav_cnt, lock_timer, lock_resets, clear_timer, shake_t;
static s32 score, lines, level;
static int sound_on;

static int ai_rot, ai_x, ai_wait;
static u8 ai_board[H][W];

// Tiny note sequencer on channel 2 for jingles: pairs of (frequency register, frames).
static const u16 *jingle;
static int jingle_left;
static const u16 JINGLE_START[] = {1798, 6, 1849, 6, 1899, 6, 1923, 12, 0};
static const u16 JINGLE_LEVEL[] = {1849, 5, 1923, 5, 1949, 10, 0};

// ---------------------------------------------------------------------------------------------
// Helpers

static u32 rand16(void) {
    rng = rng * 1664525u + 1013904223u;
    return rng >> 16;
}

static void vblank_wait(void) { __asm__ volatile("swi 0x05" ::: "r0", "r1", "r2", "r3", "memory"); }

static int iabs(int v) { return v < 0 ? -v : v; }

static u16 mix(u16 c, u16 to, int num, int den) {
    int r = c & 31, g = (c >> 5) & 31, b = (c >> 10) & 31;
    int tr = to & 31, tg = (to >> 5) & 31, tb = (to >> 10) & 31;
    r += (tr - r) * num / den;
    g += (tg - g) * num / den;
    b += (tb - b) * num / den;
    return RGB(r, g, b);
}

static void tile_from_str(volatile u32 *dst, const char *s) {
    for (int y = 0; y < 8; y++) {
        u32 row = 0;
        for (int x = 0; x < 8; x++) {
            char ch = s[y * 8 + x];
            u32 v = (ch >= '0' && ch <= '9') ? (u32)(ch - '0') : 0;
            row |= v << (x * 4);
        }
        dst[y] = row;
    }
}

static void solid_tile(volatile u32 *dst, u32 color) {
    for (int y = 0; y < 8; y++) dst[y] = color * 0x11111111u;
}

static const Glyph *find_glyph(char c) {
    for (unsigned i = 0; i < sizeof FONT / sizeof FONT[0]; i++)
        if (FONT[i].c == c) return &FONT[i];
    return 0;
}

static int glyph_px(const Glyph *g, int x, int y) {
    if (!g || x < 0 || x > 4 || y < 0 || y > 6) return 0;
    return (g->rows[y] >> (4 - x)) & 1;
}

static void font_tile(volatile u32 *dst, char c, u32 background) {
    const Glyph *g = find_glyph(c);
    for (int y = 0; y < 8; y++) {
        u32 row = 0;
        for (int x = 0; x < 8; x++) {
            u32 v = background;
            if (glyph_px(g, x - 1, y)) v = 1;
            else if (glyph_px(g, x - 2, y - 1)) v = 2;
            row |= v << (x * 4);
        }
        dst[y] = row;
    }
}

static void block_bank(volatile u16 *pal, int bank, u16 base) {
    pal[bank * 16 + 1] = base;
    pal[bank * 16 + 2] = mix(base, RGB(31, 31, 31), 1, 2);
    pal[bank * 16 + 3] = mix(base, 0, 3, 8);
    pal[bank * 16 + 4] = mix(base, RGB(31, 31, 31), 3, 4);
}

static void put(int sbb, int col, int row, u16 entry) { SCREENBLOCK(sbb)[row * 32 + col] = entry; }

static void text(int sbb, int col, int row, const char *s, int bank, int boxed) {
    for (; *s; s++, col++) put(sbb, col, row, (u16)((*s + (boxed ? T_BOX : 0)) | (bank << 12)));
}

static void number(int col, int row, s32 v, int width) {
    char buf[12];
    int i = width;
    buf[i] = 0;
    do {
        buf[--i] = (char)('0' + v % 10);
        v /= 10;
    } while (v && i > 0);
    while (i > 0) buf[--i] = ' ';
    text(SBB_FIELD, col, row, buf, PB_TEXT, 0);
}

// ---------------------------------------------------------------------------------------------
// Sound

static void sfx_tone(int freq, int vol, int step) {
    if (!sound_on || jingle) return;
    SND2ENV = (u16)((vol << 12) | (step << 8) | (2 << 6) | 56);
    SND2FREQ = (u16)(0xC000 | freq);
}

static void sfx_noise(int vol, int step, int shift) {
    if (!sound_on) return;
    SND4ENV = (u16)((vol << 12) | (step << 8));
    SND4FREQ = (u16)(0x8000 | (shift << 4) | 3);
}

static void sfx_sweep(int sweep, int freq, int step) {
    if (!sound_on) return;
    SND1SWEEP = (u16)sweep;
    SND1ENV = (u16)((13 << 12) | (step << 8) | (2 << 6));
    SND1FREQ = (u16)(0x8000 | freq);
}

static void play_jingle(const u16 *j) {
    if (!sound_on) return;
    jingle = j;
    jingle_left = 0;
}

static void jingle_tick(void) {
    if (!jingle || --jingle_left > 0) return;
    if (!jingle[0]) {
        jingle = 0;
        return;
    }
    SND2ENV = (u16)((11 << 12) | (3 << 8) | (2 << 6));
    SND2FREQ = (u16)(0x8000 | jingle[0]);
    jingle_left = jingle[1];
    jingle += 2;
}

// ---------------------------------------------------------------------------------------------
// Rules

static int cell(u16 mask, int i) { return (mask >> (15 - i)) & 1; }

static int fits_in(u8 f[H][W], int t, int r, int x, int y) {
    u16 m = SHAPES[t][r & 3];
    for (int i = 0; i < 16; i++) {
        if (!cell(m, i)) continue;
        int cx = x + (i & 3), cy = y + (i >> 2);
        if (cx < 0 || cx >= W || cy >= H) return 0;
        if (cy >= 0 && f[cy][cx]) return 0;
    }
    return 1;
}

static int fits(int r, int x, int y) { return fits_in(field, pt, r, x, y); }

static void stamp(u8 f[H][W], int t, int r, int x, int y) {
    u16 m = SHAPES[t][r & 3];
    for (int i = 0; i < 16; i++)
        if (cell(m, i) && y + (i >> 2) >= 0) f[y + (i >> 2)][x + (i & 3)] = (u8)(t + 1);
}

static int row_full(u8 f[H][W], int r) {
    for (int c = 0; c < W; c++)
        if (!f[r][c]) return 0;
    return 1;
}

static int collapse(u8 f[H][W]) {
    int dst = H - 1, n = 0;
    for (int src = H - 1; src >= 0; src--) {
        if (row_full(f, src)) {
            n++;
            continue;
        }
        if (dst != src)
            for (int c = 0; c < W; c++) f[dst][c] = f[src][c];
        dst--;
    }
    for (; dst >= 0; dst--)
        for (int c = 0; c < W; c++) f[dst][c] = 0;
    return n;
}

static int bag_next(void) {
    if (bag_n == 0) {
        for (int i = 0; i < 7; i++) bag[i] = (u8)i;
        for (int i = 6; i > 0; i--) {
            int j = (int)(rand16() % (u32)(i + 1));
            u8 t = bag[i];
            bag[i] = bag[j];
            bag[j] = t;
        }
        bag_n = 7;
    }
    return bag[--bag_n];
}

// ---------------------------------------------------------------------------------------------
// Demo player: tries every rotation and column, scores the board it leaves.

static int ai_eval(u8 f[H][W]) {
    int agg = 0, holes = 0, bump = 0, prev = -1;
    for (int c = 0; c < W; c++) {
        int r = 0;
        while (r < H && !f[r][c]) r++;
        int h = H - r;
        for (; r < H; r++)
            if (!f[r][c]) holes++;
        agg += h;
        if (prev >= 0) bump += iabs(h - prev);
        prev = h;
    }
    return -51 * agg - 36 * holes - 18 * bump;
}

static void ai_plan(void) {
    int best = -0x7FFFFFFF;
    ai_rot = pr;
    ai_x = px;
    int nrot = pt == 1 ? 1 : 4;
    for (int r = 0; r < nrot; r++) {
        for (int x = -2; x < W; x++) {
            if (!fits(r, x, py)) continue;
            int y = py;
            while (fits(r, x, y + 1)) y++;
            for (int rr = 0; rr < H; rr++)
                for (int c = 0; c < W; c++) ai_board[rr][c] = field[rr][c];
            stamp(ai_board, pt, r, x, y);
            int n = collapse(ai_board);
            int s = ai_eval(ai_board) + 76 * n + (int)(rand16() & 7);
            if (s > best) {
                best = s;
                ai_rot = r;
                ai_x = x;
            }
        }
    }
    ai_wait = 14;
}

static void ai_input(Input *in) {
    if (!active || clear_timer) return;
    if (--ai_wait > 0) return;
    ai_wait = 4;
    if (pr != ai_rot) in->rot_cw = 1;
    else if (px < ai_x) in->dx = 1;
    else if (px > ai_x) in->dx = -1;
    else {
        in->hard = 1;
        ai_wait = 10;
    }
}

// ---------------------------------------------------------------------------------------------
// Game

static void start_game(int m);

static void game_over(void) {
    active = 0;
    over_from_demo = mode == M_DEMO;
    mode = M_OVER;
    over_timer = 0;
    sfx_sweep((3 << 4) | (1 << 3) | 2, 1798, 5);
}

static void spawn(void) {
    pt = next_q[0];
    next_q[0] = next_q[1];
    next_q[1] = next_q[2];
    next_q[2] = bag_next();
    pr = 0;
    px = 3;
    py = 1;
    grav_cnt = lock_timer = lock_resets = 0;
    active = 1;
    if (!fits(pr, px, py)) {
        game_over();
        return;
    }
    if (mode == M_DEMO) ai_plan();
}

static void lock_piece(void) {
    u16 m = SHAPES[pt][pr];
    int visible = 0;
    for (int i = 0; i < 16; i++)
        if (cell(m, i) && py + (i >> 2) >= 2) visible = 1;
    stamp(field, pt, pr, px, py);
    active = 0;
    hold_used = 0;
    if (!visible) {
        game_over();
        return;
    }
    int n = 0;
    for (int r = 0; r < H; r++) n += full_row[r] = (u8)row_full(field, r);
    if (!n) {
        sfx_noise(8, 1, 6);
        spawn();
        return;
    }
    static const s32 POINTS[5] = {0, 100, 300, 500, 800};
    score += POINTS[n] * (level + 1);
    if (score > 9999999) score = 9999999;
    lines += n;
    clear_timer = 24;
    if (n == 4) {
        shake_t = 10;
        sfx_sweep((1 << 4) | 2, 1750, 4);
    } else {
        sfx_sweep((2 << 4) | 3, 1798, 2);
    }
    if (lines / 10 > level) {
        level = lines / 10;
        play_jingle(JINGLE_LEVEL);
    }
}

static void moved(void) {
    if (!fits(pr, px, py + 1) && lock_resets < 15) {
        lock_timer = 0;
        lock_resets++;
    }
}

static void try_move(int dx) {
    if (fits(pr, px + dx, py)) {
        px += dx;
        moved();
        sfx_tone(1899, 6, 1);
    }
}

static void try_rotate(int dir) {
    static const s32 KICKS[][2] = {{0, 0}, {-1, 0}, {1, 0}, {-2, 0}, {2, 0}, {0, -1}, {-1, -1}, {1, -1}};
    int nr = (pr + dir) & 3;
    for (unsigned k = 0; k < sizeof KICKS / sizeof KICKS[0]; k++) {
        if (fits(nr, px + KICKS[k][0], py + KICKS[k][1])) {
            pr = nr;
            px += KICKS[k][0];
            py += KICKS[k][1];
            moved();
            sfx_tone(1949, 7, 1);
            return;
        }
    }
}

static void do_hold(void) {
    if (hold_used) return;
    int t = pt;
    if (hold_piece < 0) {
        hold_piece = t;
        spawn();
    } else {
        pt = hold_piece;
        hold_piece = t;
        pr = 0;
        px = 3;
        py = 1;
        grav_cnt = lock_timer = lock_resets = 0;
        if (!fits(pr, px, py)) game_over();
    }
    hold_used = 1;
    sfx_tone(1798, 7, 2);
}

static void game_step(const Input *in) {
    if (clear_timer) {
        if (--clear_timer == 0) {
            collapse(field);
            for (int r = 0; r < H; r++) full_row[r] = 0;
            spawn();
        }
        return;
    }
    if (!active) return;
    if (in->hold) {
        do_hold();
        if (!active) return;
    }
    if (in->rot_cw) try_rotate(1);
    if (in->rot_ccw) try_rotate(-1);
    if (in->dx) try_move(in->dx);
    if (in->hard) {
        int rows = 0;
        while (fits(pr, px, py + 1)) {
            py++;
            rows++;
        }
        score += 2 * rows;
        if (shake_t < 4) shake_t = 4;
        sfx_noise(13, 2, 5);
        lock_piece();
        return;
    }
    int g = GRAVITY[level < 20 ? level : 20];
    if (in->soft && g > 2) g = 2;
    if (fits(pr, px, py + 1)) {
        lock_timer = 0;
        if (++grav_cnt >= g) {
            grav_cnt = 0;
            py++;
            if (in->soft) score++;
        }
    } else if (++lock_timer >= 30) {
        lock_piece();
    }
}

static void player_input(Input *in) {
    int dir = (keys & K_RIGHT) ? 1 : (keys & K_LEFT) ? -1 : 0;
    if (dir != das_dir) {
        das_dir = dir;
        das_timer = 0;
        in->dx = dir;
    } else if (dir) {
        das_timer++;
        if (das_timer >= 12 && ((das_timer - 12) & 1) == 0) in->dx = dir;
    }
    in->rot_cw = (pressed & K_A) != 0;
    in->rot_ccw = (pressed & K_B) != 0;
    in->hard = (pressed & K_UP) != 0;
    in->soft = (keys & K_DOWN) != 0;
    in->hold = (pressed & (K_L | K_R)) != 0;
}

static void start_game(int m) {
    for (int r = 0; r < H; r++) {
        full_row[r] = 0;
        for (int c = 0; c < W; c++) field[r][c] = 0;
    }
    rng ^= frame * 2654435761u;
    score = lines = level = 0;
    bag_n = 0;
    hold_piece = -1;
    hold_used = 0;
    clear_timer = shake_t = 0;
    das_dir = das_timer = 0;
    for (int i = 0; i < 3; i++) next_q[i] = bag_next();
    mode = m;
    sound_on = m == M_PLAY;
    jingle = 0;
    play_jingle(JINGLE_START);
    spawn();
}

static void update(void) {
    Input in = {0, 0, 0, 0, 0, 0};
    if (shake_t) shake_t--;
    switch (mode) {
    case M_DEMO:
        if (pressed & K_START) {
            start_game(M_PLAY);
            return;
        }
        ai_input(&in);
        game_step(&in);
        break;
    case M_PLAY:
        if (pressed & K_START) {
            mode = M_PAUSE;
            sfx_tone(1700, 8, 2);
            return;
        }
        player_input(&in);
        game_step(&in);
        break;
    case M_PAUSE:
        if (pressed & K_START) mode = M_PLAY;
        break;
    case M_OVER:
        over_timer++;
        if ((pressed & K_START) && over_timer > 20) start_game(M_PLAY);
        else if (over_timer > (over_from_demo ? 150 : 900)) start_game(M_DEMO);
        break;
    }
}

// ---------------------------------------------------------------------------------------------
// Drawing

static int shake_offset(void) {
    static const s8 SHAKE[] = {0, 1, -1, 1, -2, 2, -2, 3, -3, 3, -3};
    return SHAKE[shake_t];
}

static void spr(int x, int y, int tile, int pal, int semi) {
    if (nspr >= 32) return;
    u16 *o = &oam_buf[nspr++ * 4];
    o[0] = (u16)((y & 0xFF) | (semi ? 0x0400 : 0));
    o[1] = (u16)(x & 0x1FF);
    o[2] = (u16)(tile | (1 << 10) | (pal << 12));
}

static void field_piece_sprites(int t, int r, int x, int y, int tile, int semi, int sh) {
    u16 m = SHAPES[t][r];
    for (int i = 0; i < 16; i++) {
        if (!cell(m, i)) continue;
        int cy = y + (i >> 2);
        if (cy < 2) continue;
        spr((FIELD_COL + x + (i & 3)) * 8, (cy - 2) * 8 + sh, tile, t + 1, semi);
    }
}

static void preview_sprites(int t, int cx, int cy) {
    u16 m = SHAPES[t][0];
    int minc = 4, maxc = 0, minr = 4, maxr = 0;
    for (int i = 0; i < 16; i++) {
        if (!cell(m, i)) continue;
        int c = i & 3, r = i >> 2;
        if (c < minc) minc = c;
        if (c > maxc) maxc = c;
        if (r < minr) minr = r;
        if (r > maxr) maxr = r;
    }
    int ox = cx - (maxc - minc + 1) * 4 - minc * 8;
    int oy = cy - (maxr - minr + 1) * 4 - minr * 8;
    for (int i = 0; i < 16; i++)
        if (cell(m, i)) spr(ox + (i & 3) * 8, oy + (i >> 2) * 8, 1, t + 1, 0);
}

static void build_sprites(void) {
    for (int i = 0; i < 32; i++) {
        oam_buf[i * 4] = 0x0200;
        oam_buf[i * 4 + 1] = oam_buf[i * 4 + 2] = 0;
    }
    nspr = 0;
    int sh = shake_offset();
    if (active && mode != M_OVER) {
        field_piece_sprites(pt, pr, px, py, 1, 0, sh);
        int gy = py;
        while (fits(pr, px, gy + 1)) gy++;
        if (gy != py) field_piece_sprites(pt, pr, px, gy, 2, 1, sh);
    }
    for (int i = 0; i < 3; i++) preview_sprites(next_q[i], 200, 36 + i * 24 + sh);
    if (hold_piece >= 0) preview_sprites(hold_piece, 36, 128 + sh);
}

static void draw_overlay(void) {
    static int shown = -1;
    int want = -1;
    if (mode == M_DEMO) want = (frame & 63) < 44 ? 0 : 3;
    else if (mode == M_PAUSE) want = 1;
    else if (mode == M_OVER && over_timer > 40) want = 2;
    if (want == shown) return;
    shown = want;
    for (int r = 7; r <= 11; r++)
        for (int c = FIELD_COL; c < FIELD_COL + W; c++) put(SBB_OVERLAY, c, r, 0);
    if (want < 0 || want == 3) return;
    for (int r = 8; r <= 10; r++) text(SBB_OVERLAY, FIELD_COL, r, "          ", PB_TEXT, 1);
    if (want == 0) {
        text(SBB_OVERLAY, FIELD_COL + 2, 9, "PRESS", PB_ACCENT, 1);
        text(SBB_OVERLAY, FIELD_COL + 2, 10, "START", PB_ACCENT, 1);
        for (int c = FIELD_COL; c < FIELD_COL + W; c++) put(SBB_OVERLAY, c, 11, (u16)(T_BOX + ' '));
    } else if (want == 1) {
        text(SBB_OVERLAY, FIELD_COL + 2, 9, "PAUSED", PB_TEXT, 1);
    } else {
        text(SBB_OVERLAY, FIELD_COL + 1, 9, "GAME OVER", PB_ACCENT, 1);
    }
}

static void draw_field(void) {
    volatile u16 *map = SCREENBLOCK(SBB_FIELD);
    int flash = clear_timer && (clear_timer & 4);
    for (int r = 2; r < H; r++) {
        int grey = mode == M_OVER && (r - 2) < over_timer / 2;
        volatile u16 *row = &map[(r - 2) * 32 + FIELD_COL];
        for (int c = 0; c < W; c++) {
            int v = field[r][c];
            u16 e = 0;
            if (full_row[r] && clear_timer) {
                e = (u16)(T_BLOCK | ((flash ? PB_FLASH : v) << 12));
                if (clear_timer < 8 && (c < (8 - clear_timer) * 5 / 8 || c >= W - (8 - clear_timer) * 5 / 8)) e = 0;
            } else if (v) {
                e = (u16)(T_BLOCK | ((grey ? PB_GREY : v) << 12));
            }
            row[c] = e;
        }
    }
}

static void animate_palette(void) {
    // Three rings of the backdrop rotate through the bank: the diamonds seem to ripple.
    static const u16 RING[3] = {RGB(3, 4, 10), RGB(5, 4, 13), RGB(4, 7, 14)};
    int phase = (int)(frame / 12) % 3;
    int tint = (int)(frame / 4) & 63;
    tint = tint < 32 ? tint : 63 - tint;
    for (int i = 0; i < 3; i++)
        PAL_BG[PB_BACK * 16 + 1 + i] = mix(RING[(i + phase) % 3], RGB(10, 3, 12), tint, 96);
}

static void present(void) {
    int sh = shake_offset();
    BGVOFS(0) = (u16)(-sh & 0x1FF);
    BGVOFS(1) = (u16)(-sh & 0x1FF);
    BGHOFS(2) = (u16)((frame >> 1) & 0x1FF);
    BGVOFS(2) = (u16)((frame >> 2) & 0x1FF);
    for (int i = 0; i < 32 * 4; i++) OAM[i] = oam_buf[i];
    animate_palette();
    draw_field();
    number(1, 5, score, 7);
    number(1, 8, lines, 7);
    number(1, 11, level + 1, 7);
    text(SBB_FIELD, 22, 13, mode == M_DEMO ? "DEMO" : mode == M_PAUSE ? "WAIT" : "PLAY",
         mode == M_DEMO ? PB_ACCENT : PB_TEXT, 0);
    draw_overlay();
}

// ---------------------------------------------------------------------------------------------
// Setup

static void init_video(void) {
    DISPCNT = 0x0080; // forced blank while VRAM is set up

    // Palettes.
    PAL_BG[0] = RGB(1, 1, 4);
    PAL_BG[1] = RGB(31, 31, 31);
    PAL_BG[2] = RGB(2, 2, 6);
    PAL_BG[3] = RGB(3, 3, 9);
    PAL_BG[5] = RGB(7, 9, 15);
    PAL_BG[6] = RGB(13, 15, 23);
    PAL_BG[PB_ACCENT * 16 + 1] = RGB(31, 25, 8);
    PAL_BG[PB_ACCENT * 16 + 2] = RGB(2, 2, 6);
    PAL_BG[PB_ACCENT * 16 + 3] = RGB(3, 3, 9);
    for (int t = 0; t < 7; t++) {
        block_bank(PAL_BG, t + 1, PIECE_COLOR[t]);
        block_bank(PAL_OBJ, t + 1, PIECE_COLOR[t]);
    }
    block_bank(PAL_BG, PB_GREY, RGB(12, 12, 15));
    for (int i = 1; i < 5; i++) PAL_BG[PB_FLASH * 16 + i] = RGB(31, 31, 31);
    PAL_BG[PB_PANEL * 16 + 1] = RGB(4, 5, 12);
    PAL_BG[PB_WELL * 16 + 1] = RGB(0, 0, 3);
    PAL_BG[PB_WELL * 16 + 2] = RGB(4, 5, 11);

    // BG tiles.
    volatile u32 *cb0 = CHARBLOCK(0);
    for (int i = 0; i < 160 * 8; i++) cb0[i] = 0;
    tile_from_str(&cb0[T_BLOCK * 8], BLOCK_TILE);
    tile_from_str(&cb0[T_WALL * 8], WALL_TILE);
    solid_tile(&cb0[T_PANEL * 8], 1);
    tile_from_str(&cb0[T_WELL * 8], WELL_TILE);
    for (int c = 32; c < 96; c++) {
        font_tile(&cb0[c * 8], (char)c, 0);
        font_tile(&cb0[(c + T_BOX) * 8], (char)c, 3);
    }

    // Backdrop: a 16x16 pattern of concentric diamonds, as four tiles.
    volatile u32 *cb1 = CHARBLOCK(1);
    for (int t = 0; t < 4; t++) {
        for (int y = 0; y < 8; y++) {
            u32 row = 0;
            for (int x = 0; x < 8; x++) {
                int gx = (t & 1) * 8 + x, gy = (t >> 1) * 8 + y;
                int d = (iabs(2 * gx - 15) + iabs(2 * gy - 15)) / 2;
                row |= (u32)(1 + (d / 3) % 3) << (x * 4);
            }
            cb1[t * 8 + y] = row;
        }
    }

    // OBJ tiles: 0 blank, 1 block, 2 ghost outline.
    for (int i = 0; i < 3 * 8; i++) OBJ_TILES[i] = 0;
    tile_from_str(&OBJ_TILES[8], BLOCK_TILE);
    tile_from_str(&OBJ_TILES[16], GHOST_TILE);
    for (int i = 0; i < 128; i++) {
        OAM[i * 4] = 0x0200;
        oam_buf[i * 4] = 0x0200;
    }

    // Maps.
    for (int i = 0; i < 32 * 32; i++) {
        SCREENBLOCK(SBB_OVERLAY)[i] = 0;
        SCREENBLOCK(SBB_FIELD)[i] = 0;
        SCREENBLOCK(SBB_PANEL)[i] = 0;
        SCREENBLOCK(SBB_BACK)[i] = (u16)((((i >> 5) & 1) * 2 + (i & 1)) | (PB_BACK << 12));
    }
    for (int r = 0; r < 20; r++) {
        for (int c = 0; c < 30; c++) {
            u16 e = 0;
            if (c < FIELD_COL - 1 || c > FIELD_COL + W) e = (u16)(T_PANEL | (PB_PANEL << 12));
            else if (c >= FIELD_COL && c < FIELD_COL + W) e = (u16)(T_WELL | (PB_WELL << 12));
            put(SBB_PANEL, c, r, e);
        }
        put(SBB_FIELD, FIELD_COL - 1, r, T_WALL);
        put(SBB_FIELD, FIELD_COL + W, r, T_WALL);
    }

    // Static HUD text.
    text(SBB_FIELD, 1, 1, "YAGBAE", PB_ACCENT, 0);
    text(SBB_FIELD, 1, 2, "BLOCKS", PB_TEXT, 0);
    text(SBB_FIELD, 1, 4, "SCORE", PB_TEXT, 0);
    text(SBB_FIELD, 1, 7, "LINES", PB_TEXT, 0);
    text(SBB_FIELD, 1, 10, "LEVEL", PB_TEXT, 0);
    text(SBB_FIELD, 1, 13, "HOLD", PB_TEXT, 0);
    text(SBB_FIELD, 22, 1, "NEXT", PB_TEXT, 0);
    text(SBB_FIELD, 21, 15, "A/B:ROT", PB_TEXT, 0);
    text(SBB_FIELD, 21, 16, "UP:DROP", PB_TEXT, 0);
    text(SBB_FIELD, 21, 17, "L/R:HOLD", PB_TEXT, 0);
    text(SBB_FIELD, 21, 18, "ST:PAUSE", PB_TEXT, 0);

    BGCNT(0) = (u16)(1 | (0 << 2) | (SBB_FIELD << 8));
    BGCNT(1) = (u16)(2 | (0 << 2) | (SBB_PANEL << 8));
    BGCNT(2) = (u16)(3 | (1 << 2) | (SBB_BACK << 8));
    BGCNT(3) = (u16)(0 | (0 << 2) | (SBB_OVERLAY << 8));
    // Panels (BG1) are see-through over the backdrop; the ghost piece blends with the well.
    BLDCNT = (u16)((1 << 1) | (1 << 6) | (1 << 9) | (1 << 10) | (1 << 13));
    BLDALPHA = (u16)(11 | (7 << 8));

    DISPCNT = 0x1F40; // mode 0, 1D sprites, BG0-3 and OBJ on
}

static void init_sound(void) {
    SNDCNT_X = 0x0080;  // master enable first: the other registers ignore writes while off
    SNDCNT_L = 0xBB77;  // channels 1, 2, 4 to both sides, full volume
    SNDCNT_H = 0x0002;  // PSG at 100%
}

int main(void) {
    rng = 0x2545F491u;
    init_video();
    init_sound();

    BIOS_IRQ_VECTOR = (u32)irq_handler;
    DISPSTAT = 1 << 3; // VBlank IRQ
    IE = 1;
    IME = 1;

    start_game(M_DEMO);
    for (;;) {
        build_sprites();
        vblank_wait();
        present();
        jingle_tick();
        keys = (u16)(~KEYINPUT & 0x3FF);
        pressed = keys & (u16)~prev_keys;
        prev_keys = keys;
        update();
        frame++;
    }
}
