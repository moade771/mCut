#import <Foundation/Foundation.h>
#import <AppKit/AppKit.h>
#import <CommonCrypto/CommonDigest.h>
#import <pthread.h>
#include <stdint.h>
#include <stddef.h>
#include <stdlib.h>
#include <string.h>

extern void mcut_rust_handle_app_msg(intptr_t hwnd, uint32_t msg, uintptr_t wparam, intptr_t lparam);

void mcut_dispatch_main_msg(intptr_t hwnd, uint32_t msg, uintptr_t wparam, intptr_t lparam) {
    dispatch_async(dispatch_get_main_queue(), ^{
        mcut_rust_handle_app_msg(hwnd, msg, wparam, lparam);
    });
}

uint32_t mcut_display_refresh_rate(intptr_t hwnd) {
    @autoreleasepool {
        __block uint32_t hz = 60;
        void (^query)(void) = ^{
            NSScreen *scr = nil;
            if (hwnd != 0) {
                NSWindow *win = (__bridge NSWindow *)(void *)hwnd;
                scr = win.screen;
            }
            if (!scr) scr = [NSScreen mainScreen];
            if (scr) {
                if (@available(macOS 12.0, *)) {
                    NSInteger fps = scr.maximumFramesPerSecond;
                    if (fps > 1) hz = (uint32_t)fps;
                }
            }
        };
        if ([NSThread isMainThread]) {
            query();
        } else {
            // Avoid deadlocking if main thread is not running an event loop (e.g. headless tests)
            NSScreen *scr = [NSScreen mainScreen];
            if (scr) {
                if (@available(macOS 12.0, *)) {
                    NSInteger fps = scr.maximumFramesPerSecond;
                    if (fps > 1) hz = (uint32_t)fps;
                }
            }
        }
        return hz;
    }
}

// Detect macOS preferred UI language -> mCut language index:
// 0 = English, 1 = French, 2 = Arabic, 3 = Spanish, 4 = German
uint32_t mcut_system_lang(void) {
    @autoreleasepool {
        NSArray<NSString *> *langs = [NSLocale preferredLanguages];
        if (langs.count == 0) return 0;
        NSString *first = [langs[0] lowercaseString];
        if ([first hasPrefix:@"fr"]) return 1;
        if ([first hasPrefix:@"ar"]) return 2;
        if ([first hasPrefix:@"es"]) return 3;
        if ([first hasPrefix:@"de"]) return 4;
        return 0;
    }
}

void mcut_set_thread_low_priority(void) {
    pthread_set_qos_class_self_np(QOS_CLASS_BACKGROUND, 0);
}

void mcut_sha256(const uint8_t *data, size_t len, uint8_t out[32]) {
    CC_SHA256_CTX ctx;
    CC_SHA256_Init(&ctx);
    size_t off = 0;
    while (off < len) {
        size_t chunk = len - off;
        if (chunk > 0x40000000u) chunk = 0x40000000u;
        CC_SHA256_Update(&ctx, data + off, (CC_LONG)chunk);
        off += chunk;
    }
    CC_SHA256_Final(out, &ctx);
}

// Synchronous HTTPS/HTTP GET via NSURLSession.
// Returns 0 on success (status 200), non-zero on failure. Caller frees *out_buf with mcut_free.
int32_t mcut_http_get(
    const char *url_cstr,
    size_t max_bytes,
    uint8_t **out_buf,
    size_t *out_len,
    char *err_buf,
    size_t err_cap
) {
    @autoreleasepool {
        if (!url_cstr || !out_buf || !out_len) return -1;
        *out_buf = NULL;
        *out_len = 0;
        NSString *urlStr = [NSString stringWithUTF8String:url_cstr];
        NSURL *url = [NSURL URLWithString:urlStr];
        if (!url) {
            if (err_buf && err_cap > 0) snprintf(err_buf, err_cap, "invalid URL");
            return -1;
        }
        NSMutableURLRequest *req = [NSMutableURLRequest requestWithURL:url
                                                           cachePolicy:NSURLRequestReloadIgnoringLocalCacheData
                                                       timeoutInterval:20.0];
        [req setValue:@"mCut-macOS" forHTTPHeaderField:@"User-Agent"];

        dispatch_semaphore_t sem = dispatch_semaphore_create(0);
        __block NSData *respData = nil;
        __block NSURLResponse *respObj = nil;
        __block NSError *respErr = nil;

        NSURLSession *session = [NSURLSession sharedSession];
        NSURLSessionDataTask *task = [session dataTaskWithRequest:req
                                                completionHandler:^(NSData *data, NSURLResponse *response, NSError *error) {
            respData = data;
            respObj = response;
            respErr = error;
            dispatch_semaphore_signal(sem);
        }];
        [task resume];
        dispatch_semaphore_wait(sem, DISPATCH_TIME_FOREVER);

        if (respErr) {
            if (err_buf && err_cap > 0) {
                snprintf(err_buf, err_cap, "%s", [[respErr localizedDescription] UTF8String]);
            }
            return -2;
        }
        if ([respObj isKindOfClass:[NSHTTPURLResponse class]]) {
            NSInteger code = [(NSHTTPURLResponse *)respObj statusCode];
            if (code != 200) {
                if (err_buf && err_cap > 0) snprintf(err_buf, err_cap, "HTTP %ld", (long)code);
                return (int32_t)code;
            }
        }
        if (!respData) return -3;
        if (respData.length > max_bytes) {
            if (err_buf && err_cap > 0) snprintf(err_buf, err_cap, "response too large");
            return -4;
        }
        uint8_t *buf = (uint8_t *)malloc(respData.length > 0 ? respData.length : 1);
        if (!buf) return -5;
        if (respData.length > 0) {
            memcpy(buf, respData.bytes, respData.length);
        }
        *out_buf = buf;
        *out_len = respData.length;
        return 0;
    }
}

void mcut_free(void *ptr) {
    free(ptr);
}
