#import <Foundation/Foundation.h>
#import <CoreGraphics/CoreGraphics.h>
#import <CoreText/CoreText.h>
#import <AppKit/AppKit.h>
#include <stdint.h>
#include <stddef.h>
#include <stdbool.h>
#include <math.h>
#include <string.h>

// Create a CoreText font by family name (falls back to macOS system font / Menlo).
void *mcut_ct_font_new(const char *family_cstr, float px, int32_t weight, bool italic) {
    @autoreleasepool {
        CGFloat size = px > 1.0f ? (CGFloat)px : 12.0;
        NSFont *nf = nil;
        if (family_cstr && family_cstr[0] != '\0') {
            NSString *fam = [NSString stringWithUTF8String:family_cstr];
            // Map common Windows UI font names to crisp macOS equivalents
            if ([fam caseInsensitiveCompare:@"Segoe UI"] == NSOrderedSame) {
                CGFloat w = (weight >= 700) ? NSFontWeightBold : (weight >= 600) ? NSFontWeightSemibold : NSFontWeightRegular;
                nf = [NSFont systemFontOfSize:size weight:w];
            } else if ([fam caseInsensitiveCompare:@"Consolas"] == NSOrderedSame) {
                CGFloat w = (weight >= 600) ? NSFontWeightSemibold : NSFontWeightRegular;
                nf = [NSFont monospacedSystemFontOfSize:size weight:w];
            } else {
                NSFontTraitMask traits = 0;
                if (weight >= 600) traits |= NSBoldFontMask;
                if (italic) traits |= NSItalicFontMask;
                NSInteger wIdx = (weight >= 700) ? 9 : (weight >= 600) ? 7 : 5;
                nf = [[NSFontManager sharedFontManager] fontWithFamily:fam traits:traits weight:wIdx size:size];
                if (!nf) {
                    nf = [NSFont fontWithName:fam size:size];
                }
            }
        }
        if (!nf) {
            CGFloat w = (weight >= 700) ? NSFontWeightBold : (weight >= 600) ? NSFontWeightSemibold : NSFontWeightRegular;
            nf = [NSFont systemFontOfSize:size weight:w];
            if (italic) {
                nf = [[NSFontManager sharedFontManager] convertFont:nf toHaveTrait:NSItalicFontMask];
            }
        }
        return (void *)CFBridgingRetain(nf);
    }
}

void mcut_ct_font_release(void *font_ptr) {
    if (font_ptr) CFRelease((CFTypeRef)font_ptr);
}

void mcut_ct_font_metrics(void *font_ptr, float *out_ascent, float *out_descent, float *out_height) {
    @autoreleasepool {
        if (!font_ptr) return;
        CTFontRef font = (CTFontRef)font_ptr;
        CGFloat asc = CTFontGetAscent(font);
        CGFloat desc = CTFontGetDescent(font);
        CGFloat lead = CTFontGetLeading(font);
        if (out_ascent) *out_ascent = (float)asc;
        if (out_descent) *out_descent = (float)desc;
        if (out_height) *out_height = (float)ceil(asc + desc + lead);
    }
}

float mcut_ct_measure_width(void *font_ptr, const char *utf8, size_t len, float tracking) {
    @autoreleasepool {
        if (!font_ptr || !utf8 || len == 0) return 0.0f;
        NSString *str = [[NSString alloc] initWithBytes:utf8 length:len encoding:NSUTF8StringEncoding];
        if (!str || str.length == 0) return 0.0f;
        NSMutableDictionary *attrs = [NSMutableDictionary dictionaryWithObject:(__bridge id)font_ptr forKey:(NSString *)kCTFontAttributeName];
        if (fabsf(tracking) > 0.01f) {
            attrs[(NSString *)kCTKernAttributeName] = @(tracking);
        }
        NSAttributedString *as = [[NSAttributedString alloc] initWithString:str attributes:attrs];
        CTLineRef line = CTLineCreateWithAttributedString((__bridge CFAttributedStringRef)as);
        double w = CTLineGetTypographicBounds(line, NULL, NULL, NULL);
        CFRelease(line);
        return (float)ceil(w);
    }
}

// Helper to draw a single CoreText line into a top-down BGRA bitmap buffer.
// Coordinates (x, y_top) are in top-down pixel coordinates.
static void draw_ct_line_topdown(
    CGContextRef ctx,
    uint32_t buf_h,
    CTLineRef line,
    CGFloat x,
    CGFloat y_top,
    CGFloat ascent
) {
    // Flip into CoreText's bottom-up coordinate space for drawing.
    CGFloat baseline_y = (CGFloat)buf_h - (y_top + ascent);
    CGContextSetTextMatrix(ctx, CGAffineTransformIdentity);
    CGContextSetTextPosition(ctx, x, baseline_y);
    CTLineDraw(line, ctx);
}

// Draw a styled single line (used by TitleMaker in render.rs) into top-down BGRA buffer `buf`.
void mcut_ct_draw_title_line(
    uint8_t *buf,
    uint32_t buf_w,
    uint32_t buf_h,
    void *font_ptr,
    const char *utf8,
    size_t len,
    int32_t x,
    int32_t y_top,
    float tracking,
    bool underline
) {
    @autoreleasepool {
        if (!buf || !font_ptr || !utf8 || len == 0 || buf_w == 0 || buf_h == 0) return;
        NSString *str = [[NSString alloc] initWithBytes:utf8 length:len encoding:NSUTF8StringEncoding];
        if (!str || str.length == 0) return;

        CGColorSpaceRef cs = CGColorSpaceCreateDeviceRGB();
        CGBitmapInfo bi = kCGBitmapByteOrder32Little | kCGImageAlphaPremultipliedFirst;
        CGContextRef ctx = CGBitmapContextCreate(buf, buf_w, buf_h, 8, (size_t)buf_w * 4, cs, bi);
        if (!ctx) {
            CGColorSpaceRelease(cs);
            return;
        }
        CGContextSetAllowsAntialiasing(ctx, true);
        CGContextSetShouldAntialias(ctx, true);
        CGContextSetAllowsFontSmoothing(ctx, false);

        CGFloat white[4] = { 1.0, 1.0, 1.0, 1.0 };
        CGColorRef color = CGColorCreate(cs, white);
        NSMutableDictionary *attrs = [NSMutableDictionary dictionaryWithObjectsAndKeys:
            (__bridge id)font_ptr, (NSString *)kCTFontAttributeName,
            (__bridge id)color, (NSString *)kCTForegroundColorAttributeName,
            nil];
        if (fabsf(tracking) > 0.01f) {
            attrs[(NSString *)kCTKernAttributeName] = @(tracking);
        }
        if (underline) {
            attrs[(NSString *)kCTUnderlineStyleAttributeName] = @(kCTUnderlineStyleSingle);
        }
        NSAttributedString *as = [[NSAttributedString alloc] initWithString:str attributes:attrs];
        CTLineRef line = CTLineCreateWithAttributedString((__bridge CFAttributedStringRef)as);
        CGFloat asc = CTFontGetAscent((CTFontRef)font_ptr);
        draw_ct_line_topdown(ctx, buf_h, line, (CGFloat)x, (CGFloat)y_top, asc);

        CFRelease(line);
        CGColorRelease(color);
        CGContextRelease(ctx);
        CGColorSpaceRelease(cs);
    }
}


// Draw UI text into top-down BGRA buffer `buf` with clipping, alignment, ellipsis, word-wrap, and shadow.
// `align`: 0 = Left, 1 = Center, 2 = Right. `rgb_color`: 0xRRGGBB.
void mcut_ct_draw_ui_text(
    uint8_t *buf,
    uint32_t buf_w,
    uint32_t buf_h,
    void *font_ptr,
    const char *utf8,
    size_t len,
    int32_t rx,
    int32_t ry,
    int32_t rw,
    int32_t rh,
    uint32_t rgb_color,
    int32_t align,
    bool wrap,
    bool rtl,
    bool has_clip,
    int32_t cx,
    int32_t cy,
    int32_t cw,
    int32_t ch
) {
    @autoreleasepool {
        if (!buf || !font_ptr || !utf8 || len == 0 || buf_w == 0 || buf_h == 0 || rw <= 0 || rh <= 0) return;
        NSString *str = [[NSString alloc] initWithBytes:utf8 length:len encoding:NSUTF8StringEncoding];
        if (!str || str.length == 0) return;

        CGColorSpaceRef cs = CGColorSpaceCreateDeviceRGB();
        CGBitmapInfo bi = kCGBitmapByteOrder32Little | kCGImageAlphaPremultipliedFirst;
        CGContextRef ctx = CGBitmapContextCreate(buf, buf_w, buf_h, 8, (size_t)buf_w * 4, cs, bi);
        if (!ctx) {
            CGColorSpaceRelease(cs);
            return;
        }
        CGContextSetAllowsAntialiasing(ctx, true);
        CGContextSetShouldAntialias(ctx, true);

        // Clip to intersection of rect and optional clip rect (converted to bottom-up CG coords)
        CGRect rectCG = CGRectMake(rx, (CGFloat)buf_h - (ry + rh), rw, rh);
        if (has_clip) {
            CGRect clipCG = CGRectMake(cx, (CGFloat)buf_h - (cy + ch), cw, ch);
            rectCG = CGRectIntersection(rectCG, clipCG);
        }
        if (CGRectIsEmpty(rectCG)) {
            CGContextRelease(ctx);
            CGColorSpaceRelease(cs);
            return;
        }
        CGContextClipToRect(ctx, rectCG);

        CGFloat r = ((rgb_color >> 16) & 0xFF) / 255.0;
        CGFloat g = ((rgb_color >> 8) & 0xFF) / 255.0;
        CGFloat b = (rgb_color & 0xFF) / 255.0;
        CGFloat comps[4] = { r, g, b, 1.0 };
        CGColorRef color = CGColorCreate(cs, comps);

        NSDictionary *attrs = @{
            (NSString *)kCTFontAttributeName: (__bridge id)font_ptr,
            (NSString *)kCTForegroundColorAttributeName: (__bridge id)color,
        };

        CTFontRef ctFont = (CTFontRef)font_ptr;
        CGFloat asc = CTFontGetAscent(ctFont);
        CGFloat desc = CTFontGetDescent(ctFont);
        CGFloat lead = CTFontGetLeading(ctFont);
        CGFloat lineH = ceil(asc + desc + lead);

        if (!wrap) {
            NSAttributedString *as = [[NSAttributedString alloc] initWithString:str attributes:attrs];
            CTLineRef full = CTLineCreateWithAttributedString((__bridge CFAttributedStringRef)as);
            double w = CTLineGetTypographicBounds(full, NULL, NULL, NULL);
            CTLineRef line = full;
            if (w > (double)rw) {
                NSAttributedString *ellStr = [[NSAttributedString alloc] initWithString:@"…" attributes:attrs];
                CTLineRef tok = CTLineCreateWithAttributedString((__bridge CFAttributedStringRef)ellStr);
                CTLineRef trunc = CTLineCreateTruncatedLine(full, (double)rw, kCTLineTruncationEnd, tok);
                CFRelease(tok);
                if (trunc) {
                    CFRelease(full);
                    line = trunc;
                    w = CTLineGetTypographicBounds(line, NULL, NULL, NULL);
                }
            }
            CGFloat dx = (CGFloat)rx;
            if (align == 1) {
                dx = (CGFloat)rx + ((CGFloat)rw - (CGFloat)w) * 0.5;
            } else if (align == 2) {
                dx = (CGFloat)rx + (CGFloat)rw - (CGFloat)w;
            }
            CGFloat dy = (CGFloat)ry + ((CGFloat)rh - (asc + desc)) * 0.5;
            draw_ct_line_topdown(ctx, buf_h, line, dx, dy, asc);
            CFRelease(line);
        } else {
            // Word-wrapped multi-line text inside (rx, ry, rw, rh)
            NSMutableParagraphStyle *ps = [[NSMutableParagraphStyle alloc] init];
            ps.alignment = (align == 1) ? NSTextAlignmentCenter : (align == 2) ? NSTextAlignmentRight : NSTextAlignmentLeft;
            if (rtl) ps.baseWritingDirection = NSWritingDirectionRightToLeft;
            NSMutableDictionary *wAttrs = [attrs mutableCopy];
            wAttrs[NSParagraphStyleAttributeName] = ps;
            NSAttributedString *as = [[NSAttributedString alloc] initWithString:str attributes:wAttrs];
            CTTypesetterRef ts = CTTypesetterCreateWithAttributedString((__bridge CFAttributedStringRef)as);
            CFIndex start = 0;
            CFIndex total = (CFIndex)str.length;
            CGFloat curY = (CGFloat)ry;
            while (start < total && curY < (CGFloat)(ry + rh)) {
                CFIndex count = CTTypesetterSuggestLineBreak(ts, start, (double)rw);
                if (count <= 0) break;
                CTLineRef line = CTTypesetterCreateLine(ts, CFRangeMake(start, count));
                double w = CTLineGetTypographicBounds(line, NULL, NULL, NULL);
                CGFloat dx = (CGFloat)rx;
                if (align == 1) dx = (CGFloat)rx + ((CGFloat)rw - (CGFloat)w) * 0.5;
                else if (align == 2) dx = (CGFloat)rx + (CGFloat)rw - (CGFloat)w;
                draw_ct_line_topdown(ctx, buf_h, line, dx, curY, asc);
                CFRelease(line);
                start += count;
                curY += lineH;
            }
            CFRelease(ts);
        }

        CGColorRelease(color);
        CGContextRelease(ctx);
        CGColorSpaceRelease(cs);
    }
}

// Measure wrapped height in pixels for a given max width (used by hover tooltips).
float mcut_ct_measure_wrapped_height(void *font_ptr, const char *utf8, size_t len, float max_w) {
    @autoreleasepool {
        if (!font_ptr || !utf8 || len == 0 || max_w <= 1.0f) return 16.0f;
        NSString *str = [[NSString alloc] initWithBytes:utf8 length:len encoding:NSUTF8StringEncoding];
        if (!str || str.length == 0) return 16.0f;
        NSDictionary *attrs = @{ (NSString *)kCTFontAttributeName: (__bridge id)font_ptr };
        NSAttributedString *as = [[NSAttributedString alloc] initWithString:str attributes:attrs];
        CTFontRef ctFont = (CTFontRef)font_ptr;
        CGFloat lineH = ceil(CTFontGetAscent(ctFont) + CTFontGetDescent(ctFont) + CTFontGetLeading(ctFont));
        CTTypesetterRef ts = CTTypesetterCreateWithAttributedString((__bridge CFAttributedStringRef)as);
        CFIndex start = 0, total = (CFIndex)str.length;
        int lines = 0;
        while (start < total && lines < 64) {
            CFIndex count = CTTypesetterSuggestLineBreak(ts, start, (double)max_w);
            if (count <= 0) break;
            start += count;
            lines++;
        }
        CFRelease(ts);
        return (float)(fmax(1, lines) * lineH);
    }
}

// Return newline-separated sorted list of installed macOS font family names (caller frees with mcut_free).
char *mcut_font_families(void) {
    @autoreleasepool {
        NSArray<NSString *> *fams = [[NSFontManager sharedFontManager] availableFontFamilies];
        NSArray<NSString *> *sorted = [fams sortedArrayUsingSelector:@selector(localizedCaseInsensitiveCompare:)];
        NSString *joined = [sorted componentsJoinedByString:@"\n"];
        return strdup([joined UTF8String]);
    }
}


