#import <Cocoa/Cocoa.h>
#import <QuartzCore/QuartzCore.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#include <stdint.h>
#include <stddef.h>
#include <stdbool.h>
#include <stdlib.h>
#include <string.h>
#include <math.h>

// Event codes delivered from AppKit to Rust (`mcut_rust_gui_event`).
enum {
    MCUT_EV_PAINT       = 1,
    MCUT_EV_SIZE        = 2,
    MCUT_EV_CLOSE       = 3,
    MCUT_EV_DESTROY     = 4,
    MCUT_EV_MOUSEMOVE   = 5,
    MCUT_EV_MOUSELEAVE  = 6,
    MCUT_EV_LBUTTONDOWN = 7,
    MCUT_EV_LBUTTONDBL  = 8,
    MCUT_EV_LBUTTONUP   = 9,
    MCUT_EV_RBUTTONDOWN = 10,
    MCUT_EV_RBUTTONUP   = 11,
    MCUT_EV_MBUTTONDOWN = 12,
    MCUT_EV_MBUTTONUP   = 13,
    MCUT_EV_WHEEL       = 14, // wp = delta_y*120, lp = (y<<16)|x in client dev px
    MCUT_EV_HWHEEL      = 15, // wp = delta_x*120, lp = (y<<16)|x in client dev px
    MCUT_EV_KEYDOWN     = 16, // wp = vk
    MCUT_EV_KEYUP       = 17, // wp = vk
    MCUT_EV_TIMER       = 18, // wp = timer_id
    MCUT_EV_EDIT_CHANGE = 19, // wp = ctrl_id
    MCUT_EV_EDIT_FOCUS  = 20, // wp = ctrl_id
    MCUT_EV_EDIT_BLUR   = 21, // wp = ctrl_id
    MCUT_EV_EDIT_KEY    = 22, // wp = ctrl_id, lp = vk (Enter/Esc)
    MCUT_EV_DEACTIVATE  = 23, // popup lost focus
    MCUT_EV_DPI         = 24, // wp = new dpi
    MCUT_EV_SETCURSOR   = 25,
    MCUT_EV_ENTER_RESIZE = 26,
    MCUT_EV_EXIT_RESIZE  = 27,
    MCUT_EV_MAGNIFY      = 28, // wp = (intptr_t)round(magnification * 1000), lp = (y<<16)|x
};

extern void mcut_rust_gui_event(intptr_t win, bool is_popup, uint32_t ev, uintptr_t wp, intptr_t lp);
extern void mcut_rust_drop_files(intptr_t win, const char *const *paths, size_t count, int32_t x_px, int32_t y_px);
extern void mcut_rust_menu_action(int32_t tag);
extern void mcut_rust_menu_validate(int32_t tag, bool *enabled, int32_t *state);
extern void mcut_rust_open_files(const char *const *paths, size_t count);

// Special menu tag IDs matching `src/gui/host.rs` for native text-field Cut/Copy/Paste/SelectAll/Undo/Redo forwarding.
enum {
    MCUT_TAG_UNDO       = 7,
    MCUT_TAG_REDO       = 8,
    MCUT_TAG_CUT        = 9,
    MCUT_TAG_COPY       = 10,
    MCUT_TAG_PASTE      = 11,
    MCUT_TAG_SELECT_ALL = 14,
};

// ------------------------------------------------------------------ Virtual Key translation

// Maps macOS keyCode + characters to Windows VK codes used by mCut's keymap (`gui/keys.rs`).
static uint32_t mac_keycode_to_vk(NSEvent *ev) {
    unsigned short kc = ev.keyCode;
    switch (kc) {
        case 36:  return 0x0D; // Return
        case 76:  return 0x0D; // Numpad Enter
        case 48:  return 0x09; // Tab
        case 49:  return 0x20; // Space
        case 51:  return 0x08; // Backspace
        case 117: return 0x2E; // Forward Delete
        case 53:  return 0x1B; // Escape
        case 123: return 0x25; // Left
        case 126: return 0x26; // Up
        case 124: return 0x27; // Right
        case 125: return 0x28; // Down
        case 115: return 0x24; // Home
        case 119: return 0x23; // End
        case 116: return 0x21; // Page Up
        case 121: return 0x22; // Page Down
        case 122: return 0x70; // F1
        case 120: return 0x71; // F2
        case 99:  return 0x72; // F3
        case 118: return 0x73; // F4
        case 96:  return 0x74; // F5
        case 97:  return 0x75; // F6
        case 98:  return 0x76; // F7
        case 100: return 0x77; // F8
        case 101: return 0x78; // F9
        case 109: return 0x79; // F10
        case 103: return 0x7A; // F11
        case 111: return 0x7B; // F12
        case 27:  return 0xBD; // - (VK_OEM_MINUS)
        case 24:  return 0xBB; // = (VK_OEM_PLUS)
        case 33:  return 0xDB; // [ (VK_OEM_4)
        case 30:  return 0xDD; // ] (VK_OEM_6)
        case 42:  return 0xDC; // \ (VK_OEM_5)
        case 41:  return 0xBA; // ; (VK_OEM_1)
        case 39:  return 0xDE; // ' (VK_OEM_7)
        case 43:  return 0xBC; // , (VK_OEM_COMMA)
        case 47:  return 0xBE; // . (VK_OEM_PERIOD)
        case 44:  return 0xBF; // / (VK_OEM_2)
        case 50:  return 0xC0; // ` (VK_OEM_3)
        default: break;
    }
    NSString *ch = [ev charactersIgnoringModifiers];
    if (ch.length > 0) {
        unichar c = [ch characterAtIndex:0];
        if (c >= 'a' && c <= 'z') return (uint32_t)(c - 'a' + 'A');
        if (c >= 'A' && c <= 'Z') return (uint32_t)c;
        if (c >= '0' && c <= '9') return (uint32_t)c;
        switch (c) {
            case '-': return 0xBD;
            case '=': case '+': return 0xBB;
            case '[': return 0xDB;
            case ']': return 0xDD;
            case ',': return 0xBC;
            case '.': return 0xBE;
            case '/': return 0xBF;
            case ';': return 0xBA;
            case '\'': return 0xDE;
            case '\\': return 0xDC;
            case '`': return 0xC0;
            default: break;
        }
    }
    return 0;
}

static CGFloat primary_scale(void) {
    NSScreen *main = [NSScreen screens].firstObject ?: [NSScreen mainScreen];
    return main ? main.backingScaleFactor : 2.0;
}

static CGFloat primary_height_pt(void) {
    NSScreen *main = [NSScreen screens].firstObject ?: [NSScreen mainScreen];
    return main ? main.frame.size.height : 900.0;
}

static CGFloat win_scale(NSWindow *win) {
    if (win && win.backingScaleFactor > 0.0) return win.backingScaleFactor;
    return primary_scale();
}

static intptr_t pack_xy(int32_t x, int32_t y) {
    return (intptr_t)(((uint32_t)(uint16_t)(int16_t)y << 16) | (uint32_t)(uint16_t)(int16_t)x);
}

// ------------------------------------------------------------------ Custom Views & Windows

@interface McutView : NSView
@property (nonatomic, assign) bool isPopup;
@property (nonatomic, strong) NSTrackingArea *trackingArea;
@property (nonatomic, assign) NSUInteger lastModFlags;
@property (nonatomic, assign) CGImageRef frameImage;
@property (nonatomic, assign) BOOL inDrawRect;
@end

@implementation McutView

- (void)dealloc {
    if (_frameImage) {
        CGImageRelease(_frameImage);
        _frameImage = NULL;
    }
}

- (void)setFrameImage:(CGImageRef)img {
    if (_frameImage == img) return;
    if (img) CGImageRetain(img);
    if (_frameImage) CGImageRelease(_frameImage);
    _frameImage = img;
}

- (BOOL)isFlipped { return YES; }
- (BOOL)isOpaque { return !self.isPopup; }
- (BOOL)acceptsFirstResponder { return YES; }
- (BOOL)acceptsFirstMouse:(NSEvent *)event { (void)event; return YES; }

- (void)updateTrackingAreas {
    [super updateTrackingAreas];
    if (self.trackingArea) {
        [self removeTrackingArea:self.trackingArea];
    }
    NSTrackingAreaOptions opts = NSTrackingMouseEnteredAndExited | NSTrackingMouseMoved | NSTrackingActiveInKeyWindow | NSTrackingInVisibleRect;
    self.trackingArea = [[NSTrackingArea alloc] initWithRect:self.bounds options:opts owner:self userInfo:nil];
    [self addTrackingArea:self.trackingArea];
}

- (void)drawRect:(NSRect)dirtyRect {
    (void)dirtyRect;
    if (self.window) {
        self.inDrawRect = YES;
        mcut_rust_gui_event((intptr_t)(__bridge void *)self.window, self.isPopup, MCUT_EV_PAINT, 0, 0);
        self.inDrawRect = NO;
    }
    if (self.frameImage) {
        CGContextRef ctx = [NSGraphicsContext currentContext].CGContext;
        if (ctx) {
            CGRect b = NSRectToCGRect(self.bounds);
            CGContextSaveGState(ctx);
            CGContextSetInterpolationQuality(ctx, kCGInterpolationNone);
            // McutView is flipped (top-down), whereas CGContextDrawImage expects bottom-up coords.
            CGContextTranslateCTM(ctx, 0.0, b.size.height);
            CGContextScaleCTM(ctx, 1.0, -1.0);
            CGContextDrawImage(ctx, CGRectMake(0.0, 0.0, b.size.width, b.size.height), self.frameImage);
            CGContextRestoreGState(ctx);
        }
    }
}

- (intptr_t)eventPos:(NSEvent *)ev {
    NSPoint p = [self convertPoint:ev.locationInWindow fromView:nil];
    CGFloat sc = win_scale(self.window);
    return pack_xy((int32_t)llround(p.x * sc), (int32_t)llround(p.y * sc));
}

- (void)mouseMoved:(NSEvent *)ev {
    if (!self.window) return;
    intptr_t lp = [self eventPos:ev];
    mcut_rust_gui_event((intptr_t)(__bridge void *)self.window, self.isPopup, MCUT_EV_MOUSEMOVE, 0, lp);
    if (!self.isPopup) {
        mcut_rust_gui_event((intptr_t)(__bridge void *)self.window, false, MCUT_EV_SETCURSOR, 0, 0);
    }
}

- (void)mouseDragged:(NSEvent *)ev {
    if (!self.window) return;
    mcut_rust_gui_event((intptr_t)(__bridge void *)self.window, self.isPopup, MCUT_EV_MOUSEMOVE, 1, [self eventPos:ev]);
}

- (void)rightMouseDragged:(NSEvent *)ev {
    if (!self.window) return;
    mcut_rust_gui_event((intptr_t)(__bridge void *)self.window, self.isPopup, MCUT_EV_MOUSEMOVE, 2, [self eventPos:ev]);
}

- (void)otherMouseDragged:(NSEvent *)ev {
    if (!self.window) return;
    mcut_rust_gui_event((intptr_t)(__bridge void *)self.window, self.isPopup, MCUT_EV_MOUSEMOVE, 16, [self eventPos:ev]);
}

- (void)mouseExited:(NSEvent *)ev {
    (void)ev;
    if (!self.window) return;
    mcut_rust_gui_event((intptr_t)(__bridge void *)self.window, self.isPopup, MCUT_EV_MOUSELEAVE, 0, 0);
}

- (void)mouseDown:(NSEvent *)ev {
    if (!self.window) return;
    // Focus main view if clicking outside native text fields
    [self.window makeFirstResponder:self];
    // Standard macOS Control+Click acts as right-click (context menu).
    if ((ev.modifierFlags & NSEventModifierFlagControl) != 0 && !self.isPopup) {
        mcut_rust_gui_event((intptr_t)(__bridge void *)self.window, false, MCUT_EV_RBUTTONDOWN, 0, [self eventPos:ev]);
        return;
    }
    uint32_t code = (ev.clickCount >= 2 && !self.isPopup) ? MCUT_EV_LBUTTONDBL : MCUT_EV_LBUTTONDOWN;
    mcut_rust_gui_event((intptr_t)(__bridge void *)self.window, self.isPopup, code, 0, [self eventPos:ev]);
}

- (void)mouseUp:(NSEvent *)ev {
    if (!self.window) return;
    if ((ev.modifierFlags & NSEventModifierFlagControl) != 0 && !self.isPopup) {
        mcut_rust_gui_event((intptr_t)(__bridge void *)self.window, false, MCUT_EV_RBUTTONUP, 0, [self eventPos:ev]);
        return;
    }
    mcut_rust_gui_event((intptr_t)(__bridge void *)self.window, self.isPopup, MCUT_EV_LBUTTONUP, 0, [self eventPos:ev]);
}

- (void)rightMouseDown:(NSEvent *)ev {
    if (!self.window) return;
    mcut_rust_gui_event((intptr_t)(__bridge void *)self.window, self.isPopup, MCUT_EV_RBUTTONDOWN, 0, [self eventPos:ev]);
}

- (void)rightMouseUp:(NSEvent *)ev {
    if (!self.window) return;
    mcut_rust_gui_event((intptr_t)(__bridge void *)self.window, self.isPopup, MCUT_EV_RBUTTONUP, 0, [self eventPos:ev]);
}

- (void)otherMouseDown:(NSEvent *)ev {
    if (!self.window || ev.buttonNumber != 2) return;
    mcut_rust_gui_event((intptr_t)(__bridge void *)self.window, self.isPopup, MCUT_EV_MBUTTONDOWN, 0, [self eventPos:ev]);
}

- (void)otherMouseUp:(NSEvent *)ev {
    if (!self.window || ev.buttonNumber != 2) return;
    mcut_rust_gui_event((intptr_t)(__bridge void *)self.window, self.isPopup, MCUT_EV_MBUTTONUP, 0, [self eventPos:ev]);
}

- (void)scrollWheel:(NSEvent *)ev {
    if (!self.window) return;
    intptr_t lp = [self eventPos:ev];
    double dy = ev.hasPreciseScrollingDeltas ? (ev.scrollingDeltaY / 18.0) : ev.scrollingDeltaY;
    double dx = ev.hasPreciseScrollingDeltas ? (ev.scrollingDeltaX / 18.0) : ev.scrollingDeltaX;
    if (fabs(dy) > 0.01) {
        int16_t d = (int16_t)fmax(-30000.0, fmin(30000.0, round(dy * 120.0)));
        uintptr_t wp = ((uintptr_t)(uint16_t)d) << 16;
        mcut_rust_gui_event((intptr_t)(__bridge void *)self.window, self.isPopup, MCUT_EV_WHEEL, wp, lp);
    }
    if (!self.isPopup && fabs(dx) > 0.01) {
        int16_t d = (int16_t)fmax(-30000.0, fmin(30000.0, round(dx * 120.0)));
        uintptr_t wp = ((uintptr_t)(uint16_t)d) << 16;
        mcut_rust_gui_event((intptr_t)(__bridge void *)self.window, false, MCUT_EV_HWHEEL, wp, lp);
    }
}

- (void)magnifyWithEvent:(NSEvent *)ev {
    if (!self.window || self.isPopup) return;
    intptr_t delta = (intptr_t)llround(ev.magnification * 1000.0);
    if (delta != 0) {
        mcut_rust_gui_event((intptr_t)(__bridge void *)self.window, false, MCUT_EV_MAGNIFY, (uintptr_t)delta, [self eventPos:ev]);
    }
}

- (void)keyDown:(NSEvent *)ev {
    if (!self.window) return;
    uint32_t vk = mac_keycode_to_vk(ev);
    if (vk != 0) {
        mcut_rust_gui_event((intptr_t)(__bridge void *)self.window, self.isPopup, MCUT_EV_KEYDOWN, vk, 0);
    }
}

- (void)keyUp:(NSEvent *)ev {
    if (!self.window) return;
    uint32_t vk = mac_keycode_to_vk(ev);
    if (vk != 0) {
        mcut_rust_gui_event((intptr_t)(__bridge void *)self.window, self.isPopup, MCUT_EV_KEYUP, vk, 0);
    }
}

- (void)flagsChanged:(NSEvent *)ev {
    if (!self.window || self.isPopup) return;
    NSUInteger cur = ev.modifierFlags;
    NSUInteger diff = cur ^ self.lastModFlags;
    self.lastModFlags = cur;
    if (diff & NSEventModifierFlagShift) {
        bool down = (cur & NSEventModifierFlagShift) != 0;
        mcut_rust_gui_event((intptr_t)(__bridge void *)self.window, false, down ? MCUT_EV_KEYDOWN : MCUT_EV_KEYUP, 0x10, 0);
    }
    if (diff & (NSEventModifierFlagCommand | NSEventModifierFlagControl)) {
        bool down = (cur & (NSEventModifierFlagCommand | NSEventModifierFlagControl)) != 0;
        mcut_rust_gui_event((intptr_t)(__bridge void *)self.window, false, down ? MCUT_EV_KEYDOWN : MCUT_EV_KEYUP, 0x11, 0);
    }
    if (diff & NSEventModifierFlagOption) {
        bool down = (cur & NSEventModifierFlagOption) != 0;
        mcut_rust_gui_event((intptr_t)(__bridge void *)self.window, false, down ? MCUT_EV_KEYDOWN : MCUT_EV_KEYUP, 0x12, 0);
    }
}

// Drag & Drop files
- (NSDragOperation)draggingEntered:(id<NSDraggingInfo>)sender {
    (void)sender;
    return NSDragOperationCopy;
}

- (BOOL)performDragOperation:(id<NSDraggingInfo>)sender {
    if (!self.window) return NO;
    NSPasteboard *pb = [sender draggingPasteboard];
    NSArray<NSURL *> *urls = [pb readObjectsForClasses:@[[NSURL class]]
                                               options:@{NSPasteboardURLReadingFileURLsOnlyKey: @YES}];
    if (urls.count == 0) return NO;
    NSPoint p = [self convertPoint:[sender draggingLocation] fromView:nil];
    CGFloat sc = win_scale(self.window);
    int32_t x_px = (int32_t)llround(p.x * sc);
    int32_t y_px = (int32_t)llround(p.y * sc);

    const char **cpaths = (const char **)calloc(urls.count, sizeof(char *));
    size_t n = 0;
    for (NSURL *u in urls) {
        if (u.isFileURL && u.path) {
            cpaths[n++] = [u.path UTF8String];
        }
    }
    if (n > 0) {
        mcut_rust_drop_files((intptr_t)(__bridge void *)self.window, cpaths, n, x_px, y_px);
    }
    free(cpaths);
    return n > 0;
}

@end

// ------------------------------------------------------------------ Window & Popup Delegates

@interface McutWinDelegate : NSObject <NSWindowDelegate>
@property (nonatomic, assign) bool isPopup;
@end

@implementation McutWinDelegate
- (void)windowDidResize:(NSNotification *)n {
    NSWindow *w = n.object;
    if (!w) return;
    mcut_rust_gui_event((intptr_t)(__bridge void *)w, self.isPopup, MCUT_EV_SIZE, 0, 0);
}
- (void)windowWillStartLiveResize:(NSNotification *)n {
    NSWindow *w = n.object;
    if (w && !self.isPopup) mcut_rust_gui_event((intptr_t)(__bridge void *)w, false, MCUT_EV_ENTER_RESIZE, 0, 0);
}
- (void)windowDidEndLiveResize:(NSNotification *)n {
    NSWindow *w = n.object;
    if (w && !self.isPopup) mcut_rust_gui_event((intptr_t)(__bridge void *)w, false, MCUT_EV_EXIT_RESIZE, 0, 0);
}
- (void)windowDidChangeBackingProperties:(NSNotification *)n {
    NSWindow *w = n.object;
    if (w && !self.isPopup) {
        uint32_t dpi = (uint32_t)llround(win_scale(w) * 96.0);
        mcut_rust_gui_event((intptr_t)(__bridge void *)w, false, MCUT_EV_DPI, dpi, 0);
    }
}
- (BOOL)windowShouldClose:(NSWindow *)sender {
    if (self.isPopup) return YES;
    mcut_rust_gui_event((intptr_t)(__bridge void *)sender, false, MCUT_EV_CLOSE, 0, 0);
    return NO; // Rust calls mcut_win_destroy if user confirms close
}
- (void)windowWillClose:(NSNotification *)n {
    NSWindow *w = n.object;
    if (w && !self.isPopup) {
        mcut_rust_gui_event((intptr_t)(__bridge void *)w, false, MCUT_EV_DESTROY, 0, 0);
    }
}
- (void)windowDidResignKey:(NSNotification *)n {
    NSWindow *w = n.object;
    if (w && self.isPopup) {
        mcut_rust_gui_event((intptr_t)(__bridge void *)w, true, MCUT_EV_DEACTIVATE, 0, 0);
    }
}
@end

// Borderless NSPanel subclass that can become key so arrow keys / Esc work in menus
@interface McutPopupPanel : NSPanel
@end
@implementation McutPopupPanel
- (BOOL)canBecomeKeyWindow { return YES; }
@end

// ------------------------------------------------------------------ Native Inline Edit Controls

@interface McutEditDelegate : NSObject <NSTextFieldDelegate, NSTextViewDelegate>
@property (nonatomic, weak) NSWindow *parentWin;
@property (nonatomic, assign) int32_t ctrlId;
@property (nonatomic, assign) bool suppress;
@end

@implementation McutEditDelegate
- (void)controlTextDidChange:(NSNotification *)obj {
    (void)obj;
    if (!self.suppress && self.parentWin) {
        mcut_rust_gui_event((intptr_t)(__bridge void *)self.parentWin, false, MCUT_EV_EDIT_CHANGE, (uintptr_t)self.ctrlId, 0);
    }
}
- (void)controlTextDidBeginEditing:(NSNotification *)obj {
    (void)obj;
    if (self.parentWin) {
        mcut_rust_gui_event((intptr_t)(__bridge void *)self.parentWin, false, MCUT_EV_EDIT_FOCUS, (uintptr_t)self.ctrlId, 0);
    }
}
- (void)controlTextDidEndEditing:(NSNotification *)obj {
    (void)obj;
    if (self.parentWin) {
        mcut_rust_gui_event((intptr_t)(__bridge void *)self.parentWin, false, MCUT_EV_EDIT_BLUR, (uintptr_t)self.ctrlId, 0);
    }
}
- (BOOL)control:(NSControl *)control textView:(NSTextView *)textView doCommandBySelector:(SEL)commandSelector {
    (void)control; (void)textView;
    if (commandSelector == @selector(insertNewline:)) {
        if (self.parentWin) {
            mcut_rust_gui_event((intptr_t)(__bridge void *)self.parentWin, false, MCUT_EV_EDIT_KEY, (uintptr_t)self.ctrlId, 0x0D);
        }
        return YES;
    }
    if (commandSelector == @selector(cancelOperation:)) {
        if (self.parentWin) {
            mcut_rust_gui_event((intptr_t)(__bridge void *)self.parentWin, false, MCUT_EV_EDIT_KEY, (uintptr_t)self.ctrlId, 0x1B);
        }
        return YES;
    }
    return NO;
}
- (void)textDidChange:(NSNotification *)notification {
    (void)notification;
    if (!self.suppress && self.parentWin) {
        mcut_rust_gui_event((intptr_t)(__bridge void *)self.parentWin, false, MCUT_EV_EDIT_CHANGE, (uintptr_t)self.ctrlId, 0);
    }
}
- (void)textDidBeginEditing:(NSNotification *)notification {
    (void)notification;
    if (self.parentWin) {
        mcut_rust_gui_event((intptr_t)(__bridge void *)self.parentWin, false, MCUT_EV_EDIT_FOCUS, (uintptr_t)self.ctrlId, 0);
    }
}
- (void)textDidEndEditing:(NSNotification *)notification {
    (void)notification;
    if (self.parentWin) {
        mcut_rust_gui_event((intptr_t)(__bridge void *)self.parentWin, false, MCUT_EV_EDIT_BLUR, (uintptr_t)self.ctrlId, 0);
    }
}
@end

typedef struct McutEditBox {
    bool multiline;
    int32_t ctrl_id;
    void *view_ref;     // NSTextField* or NSScrollView*
    void *text_ref;     // NSTextField* or NSTextView*
    void *delegate_ref; // McutEditDelegate*
} McutEditBox;

// ------------------------------------------------------------------ Global Timers, Menu Bar & App Delegate

static NSMutableDictionary<NSNumber *, NSTimer *> *g_timers = nil;
static NSMutableArray *g_delegates = nil;
static __weak NSWindow *g_main_window = nil;
static bool g_app_ready = false;
static bool g_terminating = false;
static NSMutableArray<NSString *> *g_pending_open_paths = nil;
static NSImage *g_app_icon_img = nil;
static NSProgressIndicator *g_dock_progress = nil;

static void dispatch_open_paths_to_rust(NSArray<NSString *> *paths) {
    if (paths.count == 0) return;
    const char **cpaths = (const char **)calloc(paths.count, sizeof(char *));
    size_t n = 0;
    for (NSString *p in paths) {
        if (p.length > 0) cpaths[n++] = [p UTF8String];
    }
    if (n > 0) {
        mcut_rust_open_files(cpaths, n);
    }
    free(cpaths);
}

static bool is_text_responder_active(void) {
    NSResponder *fr = NSApp.keyWindow.firstResponder;
    return fr && ([fr isKindOfClass:[NSText class]] || [fr isKindOfClass:[NSTextView class]]);
}

@interface McutMenuTarget : NSObject <NSMenuItemValidation>
@end

@implementation McutMenuTarget
- (void)onMenuItem:(NSMenuItem *)sender {
    int32_t tag = (int32_t)sender.tag;
    // Route standard text editing commands directly to focused NSTextField / NSTextView.
    if (is_text_responder_active()) {
        SEL sel = NULL;
        switch (tag) {
            case MCUT_TAG_CUT:        sel = @selector(cut:); break;
            case MCUT_TAG_COPY:       sel = @selector(copy:); break;
            case MCUT_TAG_PASTE:      sel = @selector(paste:); break;
            case MCUT_TAG_SELECT_ALL: sel = @selector(selectAll:); break;
            case MCUT_TAG_UNDO:       sel = @selector(undo:); break;
            case MCUT_TAG_REDO:       sel = @selector(redo:); break;
            default: break;
        }
        if (sel && [NSApp sendAction:sel to:nil from:sender]) {
            return;
        }
    }
    mcut_rust_menu_action(tag);
}

- (BOOL)validateMenuItem:(NSMenuItem *)menuItem {
    int32_t tag = (int32_t)menuItem.tag;
    if (is_text_responder_active()) {
        switch (tag) {
            case MCUT_TAG_CUT:
            case MCUT_TAG_COPY:
            case MCUT_TAG_PASTE:
            case MCUT_TAG_SELECT_ALL:
            case MCUT_TAG_UNDO:
            case MCUT_TAG_REDO:
                menuItem.state = NSControlStateValueOff;
                return YES;
            default:
                break;
        }
    }
    bool enabled = true;
    int32_t state = 0;
    mcut_rust_menu_validate(tag, &enabled, &state);
    menuItem.state = state ? NSControlStateValueOn : NSControlStateValueOff;
    return enabled ? YES : NO;
}
@end

static McutMenuTarget *g_menu_target = nil;
static NSMenu *g_building_main_menu = nil;
static NSMenu *g_building_help_menu = nil;

@interface McutAppDelegate : NSObject <NSApplicationDelegate>
@end

@implementation McutAppDelegate
- (void)application:(NSApplication *)application openURLs:(NSArray<NSURL *> *)urls {
    (void)application;
    NSMutableArray<NSString *> *paths = [NSMutableArray new];
    for (NSURL *u in urls) {
        if (u.isFileURL && u.path.length > 0) {
            [paths addObject:u.path];
        }
    }
    if (paths.count == 0) return;
    if (g_app_ready) {
        dispatch_open_paths_to_rust(paths);
        if (g_main_window) {
            [g_main_window makeKeyAndOrderFront:nil];
            [NSApp activateIgnoringOtherApps:YES];
        }
    } else {
        [g_pending_open_paths addObjectsFromArray:paths];
    }
}

- (BOOL)application:(NSApplication *)sender openFile:(NSString *)filename {
    (void)sender;
    if (filename.length == 0) return NO;
    [self application:NSApp openURLs:@[[NSURL fileURLWithPath:filename]]];
    return YES;
}

- (BOOL)applicationShouldHandleReopen:(NSApplication *)sender hasVisibleWindows:(BOOL)flag {
    (void)sender;
    if (!flag && g_main_window) {
        if (g_main_window.isMiniaturized) {
            [g_main_window deminiaturize:nil];
        }
        [g_main_window makeKeyAndOrderFront:nil];
        [NSApp activateIgnoringOtherApps:YES];
    }
    return YES;
}

- (NSApplicationTerminateReply)applicationShouldTerminate:(NSApplication *)sender {
    (void)sender;
    if (g_terminating || !g_main_window) {
        return NSTerminateNow;
    }
    mcut_rust_gui_event((intptr_t)(__bridge void *)g_main_window, false, MCUT_EV_CLOSE, 0, 0);
    return NSTerminateCancel;
}
@end

static McutAppDelegate *g_app_delegate = nil;

static void ensure_app_initialized(void) {
    static bool done = false;
    if (done) return;
    done = true;
    g_timers = [NSMutableDictionary new];
    g_delegates = [NSMutableArray new];
    g_pending_open_paths = [NSMutableArray new];
    g_menu_target = [McutMenuTarget new];
    g_app_delegate = [McutAppDelegate new];
    NSApplication *app = [NSApplication sharedApplication];
    [app setActivationPolicy:NSApplicationActivationPolicyRegular];
    [app setDelegate:g_app_delegate];

    // Fallback minimal menu until Rust populates the full localized menu bar
    NSMenu *mainMenu = [NSMenu new];
    NSMenuItem *appItem = [NSMenuItem new];
    [mainMenu addItem:appItem];
    NSMenu *appMenu = [NSMenu new];
    NSMenuItem *quitItem = [[NSMenuItem alloc] initWithTitle:@"Quit mCut" action:@selector(terminate:) keyEquivalent:@"q"];
    [appMenu addItem:quitItem];
    [appItem setSubmenu:appMenu];
    [app setMainMenu:mainMenu];
}

void mcut_app_init(void) {
    @autoreleasepool {
        ensure_app_initialized();
    }
}

void mcut_app_mark_ready(void) {
    @autoreleasepool {
        g_app_ready = true;
        if (g_pending_open_paths.count > 0) {
            NSArray<NSString *> *copy = [g_pending_open_paths copy];
            [g_pending_open_paths removeAllObjects];
            dispatch_open_paths_to_rust(copy);
        }
    }
}

// ------------------------------------------------------------------ Native macOS Top Menu Bar

static NSEventModifierFlags decode_mod_mask(uint32_t m) {
    NSEventModifierFlags f = 0;
    if (m & 1) f |= NSEventModifierFlagCommand;
    if (m & 2) f |= NSEventModifierFlagShift;
    if (m & 4) f |= NSEventModifierFlagOption;
    if (m & 8) f |= NSEventModifierFlagControl;
    return f;
}

void mcut_menu_begin(
    const char *about_title,
    const char *prefs_title,
    const char *upd_title,
    const char *quit_title,
    int32_t about_tag,
    int32_t prefs_tag,
    int32_t upd_tag,
    int32_t quit_tag
) {
    @autoreleasepool {
        ensure_app_initialized();
        g_building_main_menu = [[NSMenu alloc] initWithTitle:@"MainMenu"];
        g_building_help_menu = nil;

        NSMenuItem *appItem = [NSMenuItem new];
        NSMenu *appMenu = [[NSMenu alloc] initWithTitle:@"mCut"];
        [appItem setSubmenu:appMenu];
        [g_building_main_menu addItem:appItem];

        NSString *sAbout = about_title ? [NSString stringWithUTF8String:about_title] : @"About mCut";
        NSString *sPrefs = prefs_title ? [NSString stringWithUTF8String:prefs_title] : @"Settings…";
        NSString *sUpd   = upd_title   ? [NSString stringWithUTF8String:upd_title]   : @"Check for Updates…";
        NSString *sQuit  = quit_title  ? [NSString stringWithUTF8String:quit_title]  : @"Quit mCut";

        NSMenuItem *miAbout = [[NSMenuItem alloc] initWithTitle:sAbout action:@selector(onMenuItem:) keyEquivalent:@""];
        miAbout.target = g_menu_target;
        miAbout.tag = about_tag;
        [appMenu addItem:miAbout];

        [appMenu addItem:[NSMenuItem separatorItem]];

        NSMenuItem *miPrefs = [[NSMenuItem alloc] initWithTitle:sPrefs action:@selector(onMenuItem:) keyEquivalent:@","];
        miPrefs.keyEquivalentModifierMask = NSEventModifierFlagCommand;
        miPrefs.target = g_menu_target;
        miPrefs.tag = prefs_tag;
        [appMenu addItem:miPrefs];

        NSMenuItem *miUpd = [[NSMenuItem alloc] initWithTitle:sUpd action:@selector(onMenuItem:) keyEquivalent:@""];
        miUpd.target = g_menu_target;
        miUpd.tag = upd_tag;
        [appMenu addItem:miUpd];

        [appMenu addItem:[NSMenuItem separatorItem]];

        NSMenuItem *servicesItem = [[NSMenuItem alloc] initWithTitle:@"Services" action:nil keyEquivalent:@""];
        NSMenu *servicesMenu = [[NSMenu alloc] initWithTitle:@"Services"];
        servicesItem.submenu = servicesMenu;
        [appMenu addItem:servicesItem];
        [NSApp setServicesMenu:servicesMenu];

        [appMenu addItem:[NSMenuItem separatorItem]];

        NSMenuItem *miHide = [[NSMenuItem alloc] initWithTitle:@"Hide mCut" action:@selector(hide:) keyEquivalent:@"h"];
        miHide.keyEquivalentModifierMask = NSEventModifierFlagCommand;
        [appMenu addItem:miHide];

        NSMenuItem *miHideOthers = [[NSMenuItem alloc] initWithTitle:@"Hide Others" action:@selector(hideOtherApplications:) keyEquivalent:@"h"];
        miHideOthers.keyEquivalentModifierMask = NSEventModifierFlagCommand | NSEventModifierFlagOption;
        [appMenu addItem:miHideOthers];

        [appMenu addItem:[[NSMenuItem alloc] initWithTitle:@"Show All" action:@selector(unhideAllApplications:) keyEquivalent:@""]];

        [appMenu addItem:[NSMenuItem separatorItem]];

        NSMenuItem *miQuit = [[NSMenuItem alloc] initWithTitle:sQuit action:@selector(onMenuItem:) keyEquivalent:@"q"];
        miQuit.keyEquivalentModifierMask = NSEventModifierFlagCommand;
        miQuit.target = g_menu_target;
        miQuit.tag = quit_tag;
        [appMenu addItem:miQuit];
    }
}

void *mcut_menu_add_top(const char *title_cstr, bool is_help) {
    @autoreleasepool {
        if (!g_building_main_menu) return NULL;
        NSString *title = title_cstr ? [NSString stringWithUTF8String:title_cstr] : @"";
        NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:title action:nil keyEquivalent:@""];
        NSMenu *sub = [[NSMenu alloc] initWithTitle:title];
        [item setSubmenu:sub];
        [g_building_main_menu addItem:item];
        if (is_help) {
            g_building_help_menu = sub;
        }
        return (__bridge void *)sub;
    }
}

void *mcut_menu_add_submenu(void *parent_ptr, const char *title_cstr) {
    @autoreleasepool {
        if (!parent_ptr) return NULL;
        NSMenu *parent = (__bridge NSMenu *)parent_ptr;
        NSString *title = title_cstr ? [NSString stringWithUTF8String:title_cstr] : @"";
        NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:title action:nil keyEquivalent:@""];
        NSMenu *sub = [[NSMenu alloc] initWithTitle:title];
        [item setSubmenu:sub];
        [parent addItem:item];
        return (__bridge void *)sub;
    }
}

void mcut_menu_add_item(void *menu_ptr, const char *title_cstr, int32_t tag, const char *key_equiv, uint32_t mod_mask) {
    @autoreleasepool {
        if (!menu_ptr) return;
        NSMenu *menu = (__bridge NSMenu *)menu_ptr;
        NSString *title = title_cstr ? [NSString stringWithUTF8String:title_cstr] : @"";
        NSString *ke = (key_equiv && key_equiv[0]) ? [NSString stringWithUTF8String:key_equiv] : @"";
        NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:title action:@selector(onMenuItem:) keyEquivalent:ke];
        if (ke.length > 0) {
            item.keyEquivalentModifierMask = decode_mod_mask(mod_mask);
        }
        item.target = g_menu_target;
        item.tag = tag;
        [menu addItem:item];
    }
}

void mcut_menu_add_sep(void *menu_ptr) {
    @autoreleasepool {
        if (!menu_ptr) return;
        NSMenu *menu = (__bridge NSMenu *)menu_ptr;
        [menu addItem:[NSMenuItem separatorItem]];
    }
}

void mcut_menu_add_standard_fullscreen(void *menu_ptr, const char *title_cstr) {
    @autoreleasepool {
        if (!menu_ptr) return;
        NSMenu *menu = (__bridge NSMenu *)menu_ptr;
        NSString *title = title_cstr ? [NSString stringWithUTF8String:title_cstr] : @"Toggle Full Screen";
        NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:title action:@selector(toggleFullScreen:) keyEquivalent:@"f"];
        item.keyEquivalentModifierMask = NSEventModifierFlagControl | NSEventModifierFlagCommand;
        [menu addItem:item];
    }
}

void mcut_menu_add_standard_close(void *menu_ptr, const char *title_cstr) {
    @autoreleasepool {
        if (!menu_ptr) return;
        NSMenu *menu = (__bridge NSMenu *)menu_ptr;
        NSString *title = title_cstr ? [NSString stringWithUTF8String:title_cstr] : @"Close Window";
        NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:title action:@selector(performClose:) keyEquivalent:@"w"];
        item.keyEquivalentModifierMask = NSEventModifierFlagCommand;
        [menu addItem:item];
    }
}

void mcut_menu_commit(void) {
    @autoreleasepool {
        if (!g_building_main_menu) return;
        // Insert standard macOS "Window" menu right before Help (or at the end)
        NSMenuItem *winItem = [[NSMenuItem alloc] initWithTitle:@"Window" action:nil keyEquivalent:@""];
        NSMenu *winMenu = [[NSMenu alloc] initWithTitle:@"Window"];
        [winItem setSubmenu:winMenu];

        // Omit Cmd+M on Minimize because Cmd+M is mCut's Export shortcut.
        [winMenu addItem:[[NSMenuItem alloc] initWithTitle:@"Minimize" action:@selector(performMiniaturize:) keyEquivalent:@""]];
        [winMenu addItem:[[NSMenuItem alloc] initWithTitle:@"Zoom" action:@selector(performZoom:) keyEquivalent:@""]];
        [winMenu addItem:[NSMenuItem separatorItem]];
        [winMenu addItem:[[NSMenuItem alloc] initWithTitle:@"Bring All to Front" action:@selector(arrangeInFront:) keyEquivalent:@""]];

        NSInteger insertIdx = g_building_main_menu.numberOfItems;
        if (g_building_help_menu && insertIdx > 0) {
            insertIdx -= 1;
        }
        [g_building_main_menu insertItem:winItem atIndex:insertIdx];

        [NSApp setMainMenu:g_building_main_menu];
        [NSApp setWindowsMenu:winMenu];
        if (g_building_help_menu) {
            [NSApp setHelpMenu:g_building_help_menu];
        }
        g_building_main_menu = nil;
        g_building_help_menu = nil;
    }
}

// ------------------------------------------------------------------ Dock Progress & Title Bar Document Proxy

void mcut_dock_set_progress(float progress) {
    @autoreleasepool {
        NSDockTile *tile = [NSApp dockTile];
        if (progress < 0.0f) {
            if (g_dock_progress) {
                g_dock_progress = nil;
                tile.contentView = nil;
                [tile display];
            }
            return;
        }
        if (!g_dock_progress) {
            NSImageView *iv = [[NSImageView alloc] initWithFrame:NSMakeRect(0, 0, tile.size.width, tile.size.height)];
            iv.image = g_app_icon_img ?: [NSApp applicationIconImage];
            NSProgressIndicator *pi = [[NSProgressIndicator alloc] initWithFrame:NSMakeRect(8, 12, tile.size.width - 16, 14)];
            pi.indeterminate = NO;
            pi.minValue = 0.0;
            pi.maxValue = 1.0;
            pi.style = NSProgressIndicatorStyleBar;
            pi.bezeled = YES;
            [iv addSubview:pi];
            tile.contentView = iv;
            g_dock_progress = pi;
        }
        g_dock_progress.doubleValue = fmax(0.0, fmin(1.0, (double)progress));
        [tile display];
    }
}

void mcut_dock_bounce(bool critical) {
    @autoreleasepool {
        [NSApp requestUserAttention:(critical ? NSCriticalRequest : NSInformationalRequest)];
    }
}

void mcut_win_set_document(intptr_t win_ptr, const char *title_cstr, const char *path_cstr, bool edited) {
    @autoreleasepool {
        if (!win_ptr) return;
        NSWindow *win = (__bridge NSWindow *)(void *)win_ptr;
        if (title_cstr) {
            win.title = [NSString stringWithUTF8String:title_cstr];
        }
        if (path_cstr && path_cstr[0]) {
            win.representedURL = [NSURL fileURLWithPath:[NSString stringWithUTF8String:path_cstr]];
        } else {
            win.representedURL = nil;
        }
        win.documentEdited = edited ? YES : NO;
    }
}

void mcut_app_set_icon(const uint8_t *bgra, uint32_t w, uint32_t h) {
    @autoreleasepool {
        if (!bgra || w == 0 || h == 0) return;
        ensure_app_initialized();
        size_t len = (size_t)w * (size_t)h * 4;
        NSData *data = [NSData dataWithBytes:bgra length:len];
        CGDataProviderRef prov = CGDataProviderCreateWithCFData((__bridge CFDataRef)data);
        CGColorSpaceRef cs = CGColorSpaceCreateDeviceRGB();
        CGBitmapInfo bi = kCGBitmapByteOrder32Little | kCGImageAlphaPremultipliedFirst;
        CGImageRef cg = CGImageCreate(w, h, 8, 32, (size_t)w * 4, cs, bi, prov, NULL, true, kCGRenderingIntentDefault);
        CGColorSpaceRelease(cs);
        CGDataProviderRelease(prov);
        if (cg) {
            NSImage *img = [[NSImage alloc] initWithCGImage:cg size:NSMakeSize(w, h)];
            g_app_icon_img = img;
            [NSApp setApplicationIconImage:img];
            CGImageRelease(cg);
        }
    }
}

intptr_t mcut_win_create(const char *title_cstr, int32_t w_px, int32_t h_px, int32_t min_w_pt, int32_t min_h_pt) {
    @autoreleasepool {
        ensure_app_initialized();
        CGFloat sc = primary_scale();
        CGFloat w_pt = fmax(400.0, (double)w_px / sc);
        CGFloat h_pt = fmax(300.0, (double)h_px / sc);
        NSWindowStyleMask style = NSWindowStyleMaskTitled | NSWindowStyleMaskClosable | NSWindowStyleMaskMiniaturizable | NSWindowStyleMaskResizable;
        NSWindow *win = [[NSWindow alloc] initWithContentRect:NSMakeRect(100, 100, w_pt, h_pt)
                                                    styleMask:style
                                                      backing:NSBackingStoreBuffered
                                                        defer:NO];
        win.title = title_cstr ? [NSString stringWithUTF8String:title_cstr] : @"mCut";
        win.releasedWhenClosed = NO;
        win.acceptsMouseMovedEvents = YES;
        win.minSize = NSMakeSize(min_w_pt > 0 ? min_w_pt : 980, min_h_pt > 0 ? min_h_pt : 600);
        win.collectionBehavior |= NSWindowCollectionBehaviorFullScreenPrimary;
        win.tabbingMode = NSWindowTabbingModeDisallowed;
        if (@available(macOS 10.14, *)) {
            win.appearance = [NSAppearance appearanceNamed:NSAppearanceNameDarkAqua];
        }
        g_main_window = win;

        McutView *view = [[McutView alloc] initWithFrame:win.contentView.bounds];
        view.isPopup = false;
        view.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
        view.wantsLayer = YES;
        view.layer.contentsGravity = kCAGravityResize;
        [view registerForDraggedTypes:@[NSPasteboardTypeFileURL]];
        win.contentView = view;

        McutWinDelegate *del = [McutWinDelegate new];
        del.isPopup = false;
        win.delegate = del;
        [g_delegates addObject:del];

        [win center];
        return (intptr_t)CFBridgingRetain(win);
    }
}

static id<NSObject> g_export_activity = nil;

void mcut_prevent_sleep(bool active) {
    @autoreleasepool {
        if (active) {
            if (!g_export_activity) {
                NSActivityOptions opts = NSActivityUserInitiated | NSActivityIdleSystemSleepDisabled;
                g_export_activity = [[NSProcessInfo processInfo] beginActivityWithOptions:opts reason:@"mCut video export"];
            }
        } else if (g_export_activity) {
            [[NSProcessInfo processInfo] endActivity:g_export_activity];
            g_export_activity = nil;
        }
    }
}

void mcut_win_set_appearance(intptr_t win_ptr, bool dark, uint32_t bar_rgb) {
    @autoreleasepool {
        if (!win_ptr) return;
        NSWindow *win = (__bridge NSWindow *)(void *)win_ptr;
        if (@available(macOS 10.14, *)) {
            NSAppearance *app = [NSAppearance appearanceNamed:(dark ? NSAppearanceNameDarkAqua : NSAppearanceNameAqua)];
            win.appearance = app;
            [NSApp setAppearance:app];
        }
        win.titlebarAppearsTransparent = YES;
        win.backgroundColor = [NSColor colorWithSRGBRed:((bar_rgb >> 16) & 255) / 255.0
                                                  green:((bar_rgb >> 8) & 255) / 255.0
                                                   blue:(bar_rgb & 255) / 255.0
                                                  alpha:1.0];
    }
}

void mcut_win_show(intptr_t win_ptr, bool maximized) {
    @autoreleasepool {
        if (!win_ptr) return;
        NSWindow *win = (__bridge NSWindow *)(void *)win_ptr;
        [win makeKeyAndOrderFront:nil];
        [NSApp activateIgnoringOtherApps:YES];
        if (maximized && !win.isZoomed) {
            [win zoom:nil];
        }
        [win makeFirstResponder:win.contentView];
    }
}

void mcut_win_set_frame(intptr_t win_ptr, int32_t x_px, int32_t y_px, int32_t w_px, int32_t h_px) {
    @autoreleasepool {
        if (!win_ptr) return;
        NSWindow *win = (__bridge NSWindow *)(void *)win_ptr;
        CGFloat sc = primary_scale();
        CGFloat ph = primary_height_pt();
        CGFloat x = (double)x_px / sc;
        CGFloat w = (double)w_px / sc;
        CGFloat h = (double)h_px / sc;
        CGFloat y = ph - ((double)y_px / sc) - h;
        [win setFrame:NSMakeRect(x, y, w, h) display:YES];
    }
}

void mcut_win_get_frame(intptr_t win_ptr, int32_t *w_px, int32_t *h_px, bool *maximized) {
    @autoreleasepool {
        if (!win_ptr) return;
        NSWindow *win = (__bridge NSWindow *)(void *)win_ptr;
        CGFloat sc = primary_scale();
        NSRect f = win.frame;
        if (w_px) *w_px = (int32_t)llround(f.size.width * sc);
        if (h_px) *h_px = (int32_t)llround(f.size.height * sc);
        if (maximized) *maximized = win.isZoomed;
    }
}

void mcut_win_get_client_size(intptr_t win_ptr, uint32_t *w_px, uint32_t *h_px) {
    @autoreleasepool {
        if (!win_ptr) return;
        NSWindow *win = (__bridge NSWindow *)(void *)win_ptr;
        NSRect b = win.contentView.bounds;
        CGFloat sc = win_scale(win);
        if (w_px) *w_px = (uint32_t)fmax(1.0, round(b.size.width * sc));
        if (h_px) *h_px = (uint32_t)fmax(1.0, round(b.size.height * sc));
    }
}

uint32_t mcut_win_dpi(intptr_t win_ptr) {
    @autoreleasepool {
        NSWindow *win = win_ptr ? (__bridge NSWindow *)(void *)win_ptr : nil;
        return (uint32_t)llround(win_scale(win) * 96.0);
    }
}

void mcut_win_invalidate(intptr_t win_ptr) {
    @autoreleasepool {
        if (!win_ptr) return;
        NSWindow *win = (__bridge NSWindow *)(void *)win_ptr;
        [win.contentView setNeedsDisplay:YES];
    }
}

void mcut_win_present(intptr_t win_ptr, const uint8_t *bgra, uint32_t w, uint32_t h) {
    @autoreleasepool {
        if (!win_ptr || !bgra || w == 0 || h == 0) return;
        NSWindow *win = (__bridge NSWindow *)(void *)win_ptr;
        NSView *view = win.contentView;
        size_t len = (size_t)w * (size_t)h * 4;
        NSData *copy = [NSData dataWithBytes:bgra length:len];
        CGDataProviderRef prov = CGDataProviderCreateWithCFData((__bridge CFDataRef)copy);
        CGColorSpaceRef cs = CGColorSpaceCreateDeviceRGB();
        CGBitmapInfo bi = kCGBitmapByteOrder32Little | kCGImageAlphaPremultipliedFirst;
        CGImageRef img = CGImageCreate(w, h, 8, 32, (size_t)w * 4, cs, bi, prov, NULL, false, kCGRenderingIntentDefault);
        CGColorSpaceRelease(cs);
        CGDataProviderRelease(prov);
        if (img) {
            if ([view isKindOfClass:[McutView class]]) {
                McutView *mv = (McutView *)view;
                mv.frameImage = img;
                if (!mv.inDrawRect) {
                    [mv setNeedsDisplay:YES];
                }
            } else {
                [CATransaction begin];
                [CATransaction setDisableActions:YES];
                view.layer.contentsScale = win_scale(win);
                view.layer.contents = (__bridge id)img;
                [CATransaction commit];
            }
            CGImageRelease(img);
        }
    }
}

void mcut_win_destroy(intptr_t win_ptr) {
    @autoreleasepool {
        if (!win_ptr) return;
        NSWindow *win = CFBridgingRelease((void *)win_ptr);
        [win orderOut:nil];
        [win close];
    }
}

void mcut_app_run(void) {
    @autoreleasepool {
        [NSApp run];
    }
}

void mcut_app_quit(void) {
    @autoreleasepool {
        g_terminating = true;
        mcut_dock_set_progress(-1.0f);
        [NSApp stop:nil];
        // Post dummy event so [NSApp run] exits immediately
        NSEvent *ev = [NSEvent otherEventWithType:NSEventTypeApplicationDefined
                                         location:NSZeroPoint
                                    modifierFlags:0
                                        timestamp:0
                                     windowNumber:0
                                          context:nil
                                          subtype:0
                                            data1:0
                                            data2:0];
        [NSApp postEvent:ev atStart:YES];
    }
}

// ------------------------------------------------------------------ Screen / Cursor / Modifiers / Timers

void mcut_work_area(intptr_t win_ptr, int32_t *l, int32_t *t, int32_t *r, int32_t *b) {
    @autoreleasepool {
        NSScreen *scr = nil;
        if (win_ptr) {
            NSWindow *w = (__bridge NSWindow *)(void *)win_ptr;
            scr = w.screen;
        }
        if (!scr) scr = [NSScreen mainScreen] ?: [NSScreen screens].firstObject;
        CGFloat sc = primary_scale();
        CGFloat ph = primary_height_pt();
        NSRect vf = scr ? scr.visibleFrame : NSMakeRect(0, 0, 1440, 900);
        if (l) *l = (int32_t)llround(vf.origin.x * sc);
        if (r) *r = (int32_t)llround((vf.origin.x + vf.size.width) * sc);
        if (t) *t = (int32_t)llround((ph - (vf.origin.y + vf.size.height)) * sc);
        if (b) *b = (int32_t)llround((ph - vf.origin.y) * sc);
    }
}

void mcut_client_to_screen(intptr_t win_ptr, int32_t cx_px, int32_t cy_px, int32_t *sx_px, int32_t *sy_px) {
    @autoreleasepool {
        if (!win_ptr) return;
        NSWindow *win = (__bridge NSWindow *)(void *)win_ptr;
        CGFloat wsc = win_scale(win);
        CGFloat psc = primary_scale();
        CGFloat ph = primary_height_pt();
        NSPoint viewPt = NSMakePoint((double)cx_px / wsc, (double)cy_px / wsc);
        NSPoint winPt = [win.contentView convertPoint:viewPt toView:nil];
        NSPoint scrPt = [win convertPointToScreen:winPt];
        if (sx_px) *sx_px = (int32_t)llround(scrPt.x * psc);
        if (sy_px) *sy_px = (int32_t)llround((ph - scrPt.y) * psc);
    }
}

void mcut_cursor_pos(int32_t *sx_px, int32_t *sy_px) {
    @autoreleasepool {
        CGFloat psc = primary_scale();
        CGFloat ph = primary_height_pt();
        NSPoint p = [NSEvent mouseLocation];
        if (sx_px) *sx_px = (int32_t)llround(p.x * psc);
        if (sy_px) *sy_px = (int32_t)llround((ph - p.y) * psc);
    }
}

void mcut_set_cursor_pos(int32_t sx_px, int32_t sy_px) {
    CGFloat psc = primary_scale();
    CGWarpMouseCursorPosition(CGPointMake((double)sx_px / psc, (double)sy_px / psc));
}

void mcut_show_cursor(bool show) {
    if (show) {
        CGDisplayShowCursor(kCGDirectMainDisplay);
    } else {
        CGDisplayHideCursor(kCGDirectMainDisplay);
    }
}

void mcut_set_cursor(uint32_t kind) {
    @autoreleasepool {
        NSCursor *c = [NSCursor arrowCursor];
        switch (kind) {
            case 1: c = [NSCursor pointingHandCursor]; break;
            case 2: c = [NSCursor resizeLeftRightCursor]; break;
            case 3: c = [NSCursor resizeUpDownCursor]; break;
            case 4: c = [NSCursor crosshairCursor]; break;
            case 5: c = [NSCursor openHandCursor]; break;
            default: c = [NSCursor arrowCursor]; break;
        }
        [c set];
    }
}

void mcut_modifier_keys(bool *ctrl, bool *shift, bool *alt) {
    NSEventModifierFlags f = [NSEvent modifierFlags];
    // Map Cmd OR Ctrl to mCut's "ctrl" shortcut modifier so Cmd+Z/C/V/S/O/E work naturally on Mac.
    if (ctrl) *ctrl = (f & (NSEventModifierFlagCommand | NSEventModifierFlagControl)) != 0;
    if (shift) *shift = (f & NSEventModifierFlagShift) != 0;
    if (alt) *alt = (f & NSEventModifierFlagOption) != 0;
}

void mcut_timer_set(intptr_t win_ptr, uintptr_t timer_id, uint32_t ms) {
    @autoreleasepool {
        ensure_app_initialized();
        NSNumber *key = @(timer_id);
        NSTimer *old = g_timers[key];
        if (old) [old invalidate];
        NSTimer *t = [NSTimer scheduledTimerWithTimeInterval:(double)ms / 1000.0
                                                     repeats:YES
                                                       block:^(NSTimer * _Nonnull timer) {
            (void)timer;
            mcut_rust_gui_event(win_ptr, false, MCUT_EV_TIMER, timer_id, 0);
        }];
        g_timers[key] = t;
    }
}

void mcut_timer_kill(uintptr_t timer_id) {
    @autoreleasepool {
        NSNumber *key = @(timer_id);
        NSTimer *old = g_timers[key];
        if (old) {
            [old invalidate];
            [g_timers removeObjectForKey:key];
        }
    }
}

// ------------------------------------------------------------------ Popups & Tooltips

intptr_t mcut_popup_create(intptr_t parent_ptr, int32_t x_px, int32_t y_px, int32_t w_px, int32_t h_px, float corner_rad) {
    @autoreleasepool {
        CGFloat psc = primary_scale();
        CGFloat ph = primary_height_pt();
        CGFloat x = (double)x_px / psc;
        CGFloat w = fmax(10.0, (double)w_px / psc);
        CGFloat h = fmax(10.0, (double)h_px / psc);
        CGFloat y = ph - ((double)y_px / psc) - h;

        McutPopupPanel *panel = [[McutPopupPanel alloc] initWithContentRect:NSMakeRect(x, y, w, h)
                                                                  styleMask:NSWindowStyleMaskBorderless
                                                                    backing:NSBackingStoreBuffered
                                                                      defer:NO];
        panel.level = NSPopUpMenuWindowLevel;
        panel.opaque = NO;
        panel.backgroundColor = [NSColor clearColor];
        panel.hasShadow = YES;
        panel.releasedWhenClosed = NO;
        panel.acceptsMouseMovedEvents = YES;

        McutView *view = [[McutView alloc] initWithFrame:panel.contentView.bounds];
        view.isPopup = true;
        view.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
        view.wantsLayer = YES;
        view.layer.cornerRadius = (double)corner_rad / psc;
        view.layer.masksToBounds = YES;
        panel.contentView = view;

        McutWinDelegate *del = [McutWinDelegate new];
        del.isPopup = true;
        panel.delegate = del;
        [g_delegates addObject:del];

        if (parent_ptr) {
            NSWindow *parent = (__bridge NSWindow *)(void *)parent_ptr;
            [parent addChildWindow:panel ordered:NSWindowAbove];
        }
        [panel makeKeyAndOrderFront:nil];
        [panel makeFirstResponder:view];
        return (intptr_t)CFBridgingRetain(panel);
    }
}

void mcut_popup_destroy(intptr_t parent_ptr, intptr_t pop_ptr) {
    @autoreleasepool {
        if (!pop_ptr) return;
        NSWindow *pop = CFBridgingRelease((void *)pop_ptr);
        if (parent_ptr) {
            NSWindow *parent = (__bridge NSWindow *)(void *)parent_ptr;
            [parent removeChildWindow:pop];
        }
        [pop orderOut:nil];
        [pop close];
    }
}

intptr_t mcut_tip_create(void) {
    @autoreleasepool {
        NSPanel *panel = [[NSPanel alloc] initWithContentRect:NSMakeRect(0, 0, 10, 10)
                                                    styleMask:NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel
                                                      backing:NSBackingStoreBuffered
                                                        defer:NO];
        panel.level = NSFloatingWindowLevel;
        panel.opaque = NO;
        panel.backgroundColor = [NSColor clearColor];
        panel.hasShadow = YES;
        panel.ignoresMouseEvents = YES;
        panel.releasedWhenClosed = NO;

        NSView *view = [[NSView alloc] initWithFrame:panel.contentView.bounds];
        view.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
        view.wantsLayer = YES;
        panel.contentView = view;
        return (intptr_t)CFBridgingRetain(panel);
    }
}

void mcut_tip_show(intptr_t tip_ptr, int32_t x_px, int32_t y_px, const uint8_t *bgra, uint32_t w_px, uint32_t h_px) {
    @autoreleasepool {
        if (!tip_ptr || !bgra || w_px == 0 || h_px == 0) return;
        NSWindow *tip = (__bridge NSWindow *)(void *)tip_ptr;
        CGFloat psc = primary_scale();
        CGFloat ph = primary_height_pt();
        CGFloat w = (double)w_px / psc;
        CGFloat h = (double)h_px / psc;
        CGFloat x = (double)x_px / psc;
        CGFloat y = ph - ((double)y_px / psc) - h;
        [tip setFrame:NSMakeRect(x, y, w, h) display:NO];
        mcut_win_present(tip_ptr, bgra, w_px, h_px);
        [tip orderFront:nil];
    }
}

void mcut_tip_hide(intptr_t tip_ptr) {
    @autoreleasepool {
        if (!tip_ptr) return;
        NSWindow *tip = (__bridge NSWindow *)(void *)tip_ptr;
        [tip orderOut:nil];
    }
}

// ------------------------------------------------------------------ Native Inline Edit Controls

intptr_t mcut_edit_create(intptr_t parent_ptr, int32_t ctrl_id, bool multiline) {
    @autoreleasepool {
        if (!parent_ptr) return 0;
        NSWindow *parent = (__bridge NSWindow *)(void *)parent_ptr;
        McutEditBox *box = (McutEditBox *)calloc(1, sizeof(McutEditBox));
        box->multiline = multiline;
        box->ctrl_id = ctrl_id;

        McutEditDelegate *del = [McutEditDelegate new];
        del.parentWin = parent;
        del.ctrlId = ctrl_id;
        box->delegate_ref = (void *)CFBridgingRetain(del);

        if (!multiline) {
            NSTextField *tf = [[NSTextField alloc] initWithFrame:NSMakeRect(0, 0, 10, 10)];
            tf.bordered = NO;
            tf.bezeled = NO;
            tf.drawsBackground = YES;
            tf.focusRingType = NSFocusRingTypeNone;
            tf.hidden = YES;
            tf.delegate = del;
            if ([tf.cell respondsToSelector:@selector(setUsesSingleLineMode:)]) {
                ((NSTextFieldCell *)tf.cell).usesSingleLineMode = YES;
                ((NSTextFieldCell *)tf.cell).scrollable = YES;
            }
            [parent.contentView addSubview:tf];
            box->view_ref = (void *)CFBridgingRetain(tf);
            box->text_ref = box->view_ref;
        } else {
            NSScrollView *sv = [[NSScrollView alloc] initWithFrame:NSMakeRect(0, 0, 10, 10)];
            sv.hasVerticalScroller = YES;
            sv.borderType = NSNoBorder;
            sv.hidden = YES;
            NSTextView *tv = [[NSTextView alloc] initWithFrame:NSMakeRect(0, 0, 10, 10)];
            tv.richText = NO;
            tv.automaticQuoteSubstitutionEnabled = NO;
            tv.automaticDashSubstitutionEnabled = NO;
            tv.automaticTextReplacementEnabled = NO;
            tv.delegate = del;
            tv.autoresizingMask = NSViewWidthSizable;
            sv.documentView = tv;
            [parent.contentView addSubview:sv];
            box->view_ref = (void *)CFBridgingRetain(sv);
            box->text_ref = (void *)CFBridgingRetain(tv);
        }
        return (intptr_t)box;
    }
}

void mcut_edit_set_pos(intptr_t parent_ptr, intptr_t edit_ptr, int32_t x_px, int32_t y_px, int32_t w_px, int32_t h_px, bool show) {
    @autoreleasepool {
        if (!parent_ptr || !edit_ptr) return;
        NSWindow *parent = (__bridge NSWindow *)(void *)parent_ptr;
        CGFloat sc = win_scale(parent);
        McutEditBox *box = (McutEditBox *)edit_ptr;
        NSView *v = (__bridge NSView *)box->view_ref;
        if (show) {
            v.frame = NSMakeRect((double)x_px / sc, (double)y_px / sc, fmax(4.0, (double)w_px / sc), fmax(4.0, (double)h_px / sc));
            v.hidden = NO;
        } else {
            v.hidden = YES;
        }
    }
}

void mcut_edit_set_style(intptr_t edit_ptr, uint32_t bg_rgb, uint32_t fg_rgb, float font_pt) {
    @autoreleasepool {
        if (!edit_ptr) return;
        McutEditBox *box = (McutEditBox *)edit_ptr;
        NSColor *bg = [NSColor colorWithRed:((bg_rgb >> 16) & 255) / 255.0
                                      green:((bg_rgb >> 8) & 255) / 255.0
                                       blue:(bg_rgb & 255) / 255.0
                                      alpha:1.0];
        NSColor *fg = [NSColor colorWithRed:((fg_rgb >> 16) & 255) / 255.0
                                      green:((fg_rgb >> 8) & 255) / 255.0
                                       blue:(fg_rgb & 255) / 255.0
                                      alpha:1.0];
        NSFont *font = [NSFont systemFontOfSize:fmax(9.0, font_pt) weight:NSFontWeightRegular];
        if (!box->multiline) {
            NSTextField *tf = (__bridge NSTextField *)box->text_ref;
            tf.backgroundColor = bg;
            tf.textColor = fg;
            tf.font = font;
        } else {
            NSTextView *tv = (__bridge NSTextView *)box->text_ref;
            tv.backgroundColor = bg;
            tv.textColor = fg;
            tv.insertionPointColor = fg;
            tv.font = font;
        }
    }
}

void mcut_edit_set_placeholder(intptr_t edit_ptr, const char *utf8) {
    @autoreleasepool {
        if (!edit_ptr || !utf8) return;
        McutEditBox *box = (McutEditBox *)edit_ptr;
        if (!box->multiline) {
            NSTextField *tf = (__bridge NSTextField *)box->text_ref;
            tf.placeholderString = [NSString stringWithUTF8String:utf8];
        }
    }
}

void mcut_edit_set_text(intptr_t edit_ptr, const char *utf8) {
    @autoreleasepool {
        if (!edit_ptr) return;
        McutEditBox *box = (McutEditBox *)edit_ptr;
        McutEditDelegate *del = (__bridge McutEditDelegate *)box->delegate_ref;
        NSString *s = utf8 ? [NSString stringWithUTF8String:utf8] : @"";
        del.suppress = true;
        if (!box->multiline) {
            NSTextField *tf = (__bridge NSTextField *)box->text_ref;
            tf.stringValue = s;
        } else {
            NSTextView *tv = (__bridge NSTextView *)box->text_ref;
            tv.string = s;
        }
        del.suppress = false;
    }
}

char *mcut_edit_get_text(intptr_t edit_ptr) {
    @autoreleasepool {
        if (!edit_ptr) return strdup("");
        McutEditBox *box = (McutEditBox *)edit_ptr;
        NSString *s = @"";
        if (!box->multiline) {
            NSTextField *tf = (__bridge NSTextField *)box->text_ref;
            s = tf.stringValue ?: @"";
        } else {
            NSTextView *tv = (__bridge NSTextView *)box->text_ref;
            s = tv.string ?: @"";
        }
        return strdup([s UTF8String]);
    }
}

void mcut_edit_focus(intptr_t parent_ptr, intptr_t edit_ptr, bool select_all) {
    @autoreleasepool {
        if (!parent_ptr) return;
        NSWindow *parent = (__bridge NSWindow *)(void *)parent_ptr;
        if (!edit_ptr) {
            [parent makeFirstResponder:parent.contentView];
            return;
        }
        McutEditBox *box = (McutEditBox *)edit_ptr;
        if (!box->multiline) {
            NSTextField *tf = (__bridge NSTextField *)box->text_ref;
            [parent makeFirstResponder:tf];
            if (select_all) [tf selectText:nil];
        } else {
            NSTextView *tv = (__bridge NSTextView *)box->text_ref;
            [parent makeFirstResponder:tv];
            if (select_all) [tv selectAll:nil];
        }
    }
}

bool mcut_edit_is_focused(intptr_t parent_ptr, intptr_t edit_ptr) {
    @autoreleasepool {
        if (!parent_ptr || !edit_ptr) return false;
        NSWindow *parent = (__bridge NSWindow *)(void *)parent_ptr;
        NSResponder *fr = parent.firstResponder;
        if (!fr) return false;
        McutEditBox *box = (McutEditBox *)edit_ptr;
        if (!box->multiline) {
            NSTextField *tf = (__bridge NSTextField *)box->text_ref;
            return fr == tf || ([fr isKindOfClass:[NSTextView class]] && [(NSTextView *)fr delegate] == (id)tf);
        } else {
            NSTextView *tv = (__bridge NSTextView *)box->text_ref;
            return fr == tv;
        }
    }
}

// ------------------------------------------------------------------ Native macOS Dialogs & Shell

// Returns newline-separated UTF-8 paths (caller frees with mcut_free), or NULL if cancelled.
char *mcut_file_dialog(
    bool save,
    const char *title_cstr,
    const char *default_name_cstr,
    const char *ext_csv_cstr,
    bool multi
) {
    @autoreleasepool {
        if (save) {
            NSSavePanel *sp = [NSSavePanel savePanel];
            if (title_cstr && title_cstr[0]) sp.title = [NSString stringWithUTF8String:title_cstr];
            if (default_name_cstr && default_name_cstr[0]) sp.nameFieldStringValue = [NSString stringWithUTF8String:default_name_cstr];
            if (ext_csv_cstr && ext_csv_cstr[0]) {
                NSArray<NSString *> *parts = [[NSString stringWithUTF8String:ext_csv_cstr] componentsSeparatedByString:@","];
                NSMutableArray<UTType *> *types = [NSMutableArray new];
                for (NSString *e in parts) {
                    if (e.length > 0) {
                        UTType *ut = [UTType typeWithFilenameExtension:e];
                        if (ut) [types addObject:ut];
                    }
                }
                if (types.count > 0) sp.allowedContentTypes = types;
            }
            if ([sp runModal] != NSModalResponseOK || !sp.URL.path) return NULL;
            return strdup([sp.URL.path UTF8String]);
        } else {
            NSOpenPanel *op = [NSOpenPanel openPanel];
            op.canChooseFiles = YES;
            op.canChooseDirectories = NO;
            op.allowsMultipleSelection = multi;
            if (title_cstr && title_cstr[0]) op.title = [NSString stringWithUTF8String:title_cstr];
            if (ext_csv_cstr && ext_csv_cstr[0]) {
                NSArray<NSString *> *parts = [[NSString stringWithUTF8String:ext_csv_cstr] componentsSeparatedByString:@","];
                NSMutableArray<UTType *> *types = [NSMutableArray new];
                for (NSString *e in parts) {
                    if (e.length > 0) {
                        UTType *ut = [UTType typeWithFilenameExtension:e];
                        if (ut) [types addObject:ut];
                    }
                }
                if (types.count > 0) {
                    op.allowedContentTypes = types;
                    op.allowsOtherFileTypes = YES;
                }
            }
            if ([op runModal] != NSModalResponseOK || op.URLs.count == 0) return NULL;
            NSMutableArray<NSString *> *paths = [NSMutableArray new];
            for (NSURL *u in op.URLs) {
                if (u.path) [paths addObject:u.path];
            }
            NSString *joined = [paths componentsJoinedByString:@"\n"];
            return strdup([joined UTF8String]);
        }
    }
}

char *mcut_pick_folder(const char *start_dir_cstr) {
    @autoreleasepool {
        NSOpenPanel *op = [NSOpenPanel openPanel];
        op.canChooseFiles = NO;
        op.canChooseDirectories = YES;
        op.canCreateDirectories = YES;
        op.allowsMultipleSelection = NO;
        if (start_dir_cstr && start_dir_cstr[0]) {
            op.directoryURL = [NSURL fileURLWithPath:[NSString stringWithUTF8String:start_dir_cstr]];
        }
        if ([op runModal] != NSModalResponseOK || !op.URL.path) return NULL;
        return strdup([op.URL.path UTF8String]);
    }
}

// Synchronous color picker using NSAlert + NSColorWell (clean, native, returns chosen 0xRRGGBB).
int32_t mcut_pick_color(uint32_t cur_rgb, uint32_t *out_rgb) {
    @autoreleasepool {
        NSAlert *alert = [NSAlert new];
        alert.messageText = @"Choose Color";
        [alert addButtonWithTitle:@"OK"];
        [alert addButtonWithTitle:@"Cancel"];
        NSColorWell *well = [[NSColorWell alloc] initWithFrame:NSMakeRect(0, 0, 120, 44)];
        well.color = [NSColor colorWithSRGBRed:((cur_rgb >> 16) & 255) / 255.0
                                         green:((cur_rgb >> 8) & 255) / 255.0
                                          blue:(cur_rgb & 255) / 255.0
                                         alpha:1.0];
        alert.accessoryView = well;
        [well activate:YES];
        NSModalResponse resp = [alert runModal];
        [[NSColorPanel sharedColorPanel] orderOut:nil];
        if (resp != NSAlertFirstButtonReturn) return 0;
        NSColor *rgb = [well.color colorUsingColorSpace:[NSColorSpace sRGBColorSpace]];
        if (!rgb) return 0;
        uint32_t r = (uint32_t)llround(fmax(0.0, fmin(1.0, rgb.redComponent)) * 255.0);
        uint32_t g = (uint32_t)llround(fmax(0.0, fmin(1.0, rgb.greenComponent)) * 255.0);
        uint32_t b = (uint32_t)llround(fmax(0.0, fmin(1.0, rgb.blueComponent)) * 255.0);
        if (out_rgb) *out_rgb = (r << 16) | (g << 8) | b;
        return 1;
    }
}

void mcut_alert_error(const char *title_cstr, const char *msg_cstr) {
    @autoreleasepool {
        ensure_app_initialized();
        NSAlert *a = [NSAlert new];
        a.alertStyle = NSAlertStyleCritical;
        a.messageText = title_cstr ? [NSString stringWithUTF8String:title_cstr] : @"mCut";
        a.informativeText = msg_cstr ? [NSString stringWithUTF8String:msg_cstr] : @"";
        [a addButtonWithTitle:@"OK"];
        [a runModal];
    }
}

bool mcut_alert_confirm(const char *title_cstr, const char *msg_cstr) {
    @autoreleasepool {
        ensure_app_initialized();
        NSAlert *a = [NSAlert new];
        a.alertStyle = NSAlertStyleWarning;
        a.messageText = title_cstr ? [NSString stringWithUTF8String:title_cstr] : @"mCut";
        a.informativeText = msg_cstr ? [NSString stringWithUTF8String:msg_cstr] : @"";
        [a addButtonWithTitle:@"Yes"];
        [a addButtonWithTitle:@"No"];
        return [a runModal] == NSAlertFirstButtonReturn;
    }
}

void mcut_open_external(const char *target_cstr) {
    @autoreleasepool {
        if (!target_cstr || !target_cstr[0]) return;
        NSString *s = [NSString stringWithUTF8String:target_cstr];
        NSURL *url = ([s hasPrefix:@"http://"] || [s hasPrefix:@"https://"])
            ? [NSURL URLWithString:s]
            : [NSURL fileURLWithPath:s];
        if (url) {
            [[NSWorkspace sharedWorkspace] openURL:url];
        }
    }
}
