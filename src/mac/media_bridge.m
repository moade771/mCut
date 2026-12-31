#import <Foundation/Foundation.h>
#import <AVFoundation/AVFoundation.h>
#import <CoreMedia/CoreMedia.h>
#import <CoreVideo/CoreVideo.h>
#import <CoreGraphics/CoreGraphics.h>
#import <ImageIO/ImageIO.h>
#import <Metal/Metal.h>
#include <stdint.h>
#include <stddef.h>
#include <stdbool.h>
#include <stdlib.h>
#include <string.h>
#include <math.h>

static const int64_t MCUT_HNS = 10000000LL;

static int64_t cmtime_to_hns(CMTime t) {
    if (!CMTIME_IS_NUMERIC(t)) return 0;
    double secs = CMTimeGetSeconds(t);
    if (!isfinite(secs)) return 0;
    return (int64_t)llround(secs * (double)MCUT_HNS);
}

static CMTime hns_to_cmtime(int64_t hns) {
    return CMTimeMake(hns, (int32_t)MCUT_HNS);
}

// ------------------------------------------------------------------ ImageIO

int32_t mcut_image_size(const char *path_cstr, uint32_t *out_w, uint32_t *out_h) {
    @autoreleasepool {
        if (!path_cstr) return -1;
        NSURL *url = [NSURL fileURLWithPath:[NSString stringWithUTF8String:path_cstr]];
        CGImageSourceRef src = CGImageSourceCreateWithURL((__bridge CFURLRef)url, NULL);
        if (!src) return -1;
        NSDictionary *props = (__bridge_transfer NSDictionary *)CGImageSourceCopyPropertiesAtIndex(src, 0, NULL);
        CFRelease(src);
        if (!props) return -1;
        uint32_t w = [props[(NSString *)kCGImagePropertyPixelWidth] unsignedIntValue];
        uint32_t h = [props[(NSString *)kCGImagePropertyPixelHeight] unsignedIntValue];
        int orient = [props[(NSString *)kCGImagePropertyOrientation] intValue];
        if (orient >= 5 && orient <= 8) {
            uint32_t tmp = w; w = h; h = tmp;
        }
        if (w == 0 || h == 0) return -1;
        if (out_w) *out_w = w;
        if (out_h) *out_h = h;
        return 0;
    }
}

int32_t mcut_load_image_bgra(
    const char *path_cstr,
    uint32_t max_dim,
    uint32_t *out_w,
    uint32_t *out_h,
    uint8_t **out_data
) {
    @autoreleasepool {
        if (!path_cstr || !out_w || !out_h || !out_data) return -1;
        *out_data = NULL;
        NSURL *url = [NSURL fileURLWithPath:[NSString stringWithUTF8String:path_cstr]];
        CGImageSourceRef src = CGImageSourceCreateWithURL((__bridge CFURLRef)url, NULL);
        if (!src) return -1;

        NSDictionary *opts = @{
            (NSString *)kCGImageSourceCreateThumbnailFromImageAlways: @YES,
            (NSString *)kCGImageSourceCreateThumbnailWithTransform: @YES,
            (NSString *)kCGImageSourceShouldCacheImmediately: @YES,
            (NSString *)kCGImageSourceThumbnailMaxPixelSize: @(max_dim > 0 ? max_dim : 1920),
        };
        CGImageRef img = CGImageSourceCreateThumbnailAtIndex(src, 0, (__bridge CFDictionaryRef)opts);
        if (!img) {
            img = CGImageSourceCreateImageAtIndex(src, 0, NULL);
        }
        CFRelease(src);
        if (!img) return -1;

        uint32_t w = (uint32_t)CGImageGetWidth(img);
        uint32_t h = (uint32_t)CGImageGetHeight(img);
        if (w == 0 || h == 0) {
            CGImageRelease(img);
            return -1;
        }
        if (max_dim > 0 && (w > max_dim || h > max_dim)) {
            double s = (double)max_dim / (double)(w > h ? w : h);
            w = (uint32_t)fmax(1.0, round((double)w * s));
            h = (uint32_t)fmax(1.0, round((double)h * s));
        }

        size_t bytes = (size_t)w * (size_t)h * 4;
        uint8_t *buf = (uint8_t *)calloc(1, bytes);
        if (!buf) {
            CGImageRelease(img);
            return -2;
        }
        CGColorSpaceRef cs = CGColorSpaceCreateDeviceRGB();
        // Premultiplied BGRA (little-endian 32-bit, alpha first in big-endian -> BGRA in memory)
        CGBitmapInfo bi = kCGBitmapByteOrder32Little | kCGImageAlphaPremultipliedFirst;
        CGContextRef ctx = CGBitmapContextCreate(buf, w, h, 8, (size_t)w * 4, cs, bi);
        CGColorSpaceRelease(cs);
        if (!ctx) {
            free(buf);
            CGImageRelease(img);
            return -3;
        }
        // Paint opaque black background first, then draw image over it (matches WIC load_image).
        CGContextSetRGBFillColor(ctx, 0.0, 0.0, 0.0, 1.0);
        CGContextFillRect(ctx, CGRectMake(0, 0, w, h));
        CGContextSetInterpolationQuality(ctx, kCGInterpolationHigh);
        CGContextDrawImage(ctx, CGRectMake(0, 0, w, h), img);
        CGContextRelease(ctx);
        CGImageRelease(img);

        // Force alpha = 255
        for (size_t i = 3; i < bytes; i += 4) {
            buf[i] = 255;
        }
        *out_w = w;
        *out_h = h;
        *out_data = buf;
        return 0;
    }
}

// ------------------------------------------------------------------ Probe

// Returns 0 on success: kind 0=Video, 1=Audio
int32_t mcut_probe_av(
    const char *path_cstr,
    bool audio_only,
    uint32_t *out_kind,
    int64_t *out_dur_hns,
    uint32_t *out_w,
    uint32_t *out_h,
    float *out_fps,
    bool *out_has_audio
) {
    @autoreleasepool {
        if (!path_cstr) return -1;
        NSURL *url = [NSURL fileURLWithPath:[NSString stringWithUTF8String:path_cstr]];
        AVURLAsset *asset = [AVURLAsset URLAssetWithURL:url
                                                options:@{AVURLAssetPreferPreciseDurationAndTimingKey: @YES}];
        if (!asset) return -1;

        int64_t dur = cmtime_to_hns(asset.duration);
        NSArray<AVAssetTrack *> *vtracks = [asset tracksWithMediaType:AVMediaTypeVideo];
        NSArray<AVAssetTrack *> *atracks = [asset tracksWithMediaType:AVMediaTypeAudio];

        bool has_audio = atracks.count > 0;
        bool has_video = false;
        uint32_t w = 0, h = 0;
        float fps = 0.0f;

        if (!audio_only && vtracks.count > 0) {
            AVAssetTrack *vt = vtracks[0];
            CGSize nat = vt.naturalSize;
            CGAffineTransform tx = vt.preferredTransform;
            CGSize disp = CGSizeApplyAffineTransform(nat, tx);
            w = (uint32_t)llround(fabs(disp.width));
            h = (uint32_t)llround(fabs(disp.height));
            fps = vt.nominalFrameRate;
            if (fps <= 0.0f) {
                CMTime minDur = vt.minFrameDuration;
                if (CMTIME_IS_NUMERIC(minDur) && CMTimeGetSeconds(minDur) > 0.0) {
                    fps = (float)(1.0 / CMTimeGetSeconds(minDur));
                }
            }
            has_video = (w > 0 && h > 0);
            if (dur <= 0) {
                dur = cmtime_to_hns(vt.timeRange.duration);
            }
        }
        if (dur <= 0 && has_audio) {
            dur = cmtime_to_hns(atracks[0].timeRange.duration);
        }
        if (!has_video && !has_audio) return -2;
        if (dur <= 0) return -3;

        if (out_kind) *out_kind = has_video ? 0 : 1;
        if (out_dur_hns) *out_dur_hns = dur;
        if (out_w) *out_w = w;
        if (out_h) *out_h = h;
        if (out_fps) *out_fps = fps;
        if (out_has_audio) *out_has_audio = has_audio;
        return 0;
    }
}

// ------------------------------------------------------------------ VideoReader

@interface McutVideoReader : NSObject
@property (nonatomic, strong) AVURLAsset *asset;
@property (nonatomic, strong) AVAssetTrack *vtrack;
@property (nonatomic, strong) AVAssetReader *reader;
@property (nonatomic, strong) AVAssetReaderOutput *output;
@property (nonatomic, assign) uint32_t w;
@property (nonatomic, assign) uint32_t h;
@property (nonatomic, assign) bool nv12;
@property (nonatomic, assign) bool useComposition;
@property (nonatomic, assign) bool eof;
@property (nonatomic, assign) CVMetalTextureCacheRef texCache;
@property (nonatomic, assign) CVMetalTextureRef curMetalTex;
@end

@implementation McutVideoReader
- (void)dealloc {
    if (_curMetalTex) {
        CFRelease(_curMetalTex);
        _curMetalTex = NULL;
    }
    if (_texCache) {
        CFRelease(_texCache);
        _texCache = NULL;
    }
    if (_reader) {
        [_reader cancelReading];
    }
}
@end

static bool start_reader_at(McutVideoReader *vr, int64_t start_hns) {
    if (vr.reader) {
        [vr.reader cancelReading];
        vr.reader = nil;
        vr.output = nil;
    }
    if (vr.curMetalTex) {
        CFRelease(vr.curMetalTex);
        vr.curMetalTex = NULL;
    }
    NSError *err = nil;
    AVAssetReader *reader = [[AVAssetReader alloc] initWithAsset:vr.asset error:&err];
    if (!reader || err) return false;

    if (start_hns > 0) {
        reader.timeRange = CMTimeRangeMake(hns_to_cmtime(start_hns), kCMTimePositiveInfinity);
    }

    OSType pixFmt = vr.nv12 ? kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange : kCVPixelFormatType_32BGRA;
    NSMutableDictionary *settings = [NSMutableDictionary dictionaryWithDictionary:@{
        (NSString *)kCVPixelBufferPixelFormatTypeKey: @(pixFmt),
        (NSString *)kCVPixelBufferWidthKey: @(vr.w),
        (NSString *)kCVPixelBufferHeightKey: @(vr.h),
    }];
    if (!vr.nv12 && vr.texCache) {
        settings[(NSString *)kCVPixelBufferMetalCompatibilityKey] = @YES;
    }

    AVAssetReaderOutput *out = nil;
    if (vr.useComposition) {
        AVMutableVideoComposition *vc = [AVMutableVideoComposition videoCompositionWithPropertiesOfAsset:vr.asset];
        vc.renderSize = CGSizeMake(vr.w, vr.h);
        // Scale instruction to match requested renderSize
        CGSize nat = vr.vtrack.naturalSize;
        CGAffineTransform tx = vr.vtrack.preferredTransform;
        CGSize disp = CGSizeApplyAffineTransform(nat, tx);
        double dw = fabs(disp.width), dh = fabs(disp.height);
        if (dw > 0 && dh > 0 && (llround(dw) != (long long)vr.w || llround(dh) != (long long)vr.h)) {
            CGAffineTransform sc = CGAffineTransformMakeScale((double)vr.w / dw, (double)vr.h / dh);
            CGAffineTransform combined = CGAffineTransformConcat(tx, sc);
            // Re-center origin if transform shifted into negative coordinates
            CGRect r = CGRectApplyAffineTransform(CGRectMake(0, 0, nat.width, nat.height), combined);
            combined = CGAffineTransformConcat(combined, CGAffineTransformMakeTranslation(-r.origin.x, -r.origin.y));
            AVMutableVideoCompositionInstruction *inst = [AVMutableVideoCompositionInstruction videoCompositionInstruction];
            inst.timeRange = CMTimeRangeMake(kCMTimeZero, vr.asset.duration);
            AVMutableVideoCompositionLayerInstruction *li = [AVMutableVideoCompositionLayerInstruction videoCompositionLayerInstructionWithAssetTrack:vr.vtrack];
            [li setTransform:combined atTime:kCMTimeZero];
            inst.layerInstructions = @[li];
            vc.instructions = @[inst];
        }
        AVAssetReaderVideoCompositionOutput *vco = [AVAssetReaderVideoCompositionOutput assetReaderVideoCompositionOutputWithVideoTracks:@[vr.vtrack]
                                                                                                                             videoSettings:settings];
        vco.videoComposition = vc;
        vco.alwaysCopiesSampleData = NO;
        out = vco;
    } else {
        AVAssetReaderTrackOutput *to = [AVAssetReaderTrackOutput assetReaderTrackOutputWithTrack:vr.vtrack outputSettings:settings];
        to.alwaysCopiesSampleData = NO;
        out = to;
    }

    if (![reader canAddOutput:out]) return false;
    [reader addOutput:out];
    if (![reader startReading]) return false;
    vr.reader = reader;
    vr.output = out;
    vr.eof = false;
    return true;
}

void *mcut_vr_open(const char *path_cstr, uint32_t want_w, uint32_t want_h, bool nv12, void *mtl_dev_ptr, uint32_t *out_w, uint32_t *out_h) {
    @autoreleasepool {
        if (!path_cstr) return NULL;
        NSURL *url = [NSURL fileURLWithPath:[NSString stringWithUTF8String:path_cstr]];
        AVURLAsset *asset = [AVURLAsset URLAssetWithURL:url
                                                options:@{AVURLAssetPreferPreciseDurationAndTimingKey: @YES}];
        NSArray<AVAssetTrack *> *vtracks = [asset tracksWithMediaType:AVMediaTypeVideo];
        if (vtracks.count == 0) return NULL;
        AVAssetTrack *vt = vtracks[0];
        CGSize nat = vt.naturalSize;
        CGAffineTransform tx = vt.preferredTransform;
        CGSize disp = CGSizeApplyAffineTransform(nat, tx);
        uint32_t dw = (uint32_t)llround(fabs(disp.width));
        uint32_t dh = (uint32_t)llround(fabs(disp.height));
        if (dw == 0 || dh == 0) return NULL;

        uint32_t w = (want_w > 0 && want_h > 0) ? ((want_w > 2 ? want_w : 2) & ~1u) : dw;
        uint32_t h = (want_w > 0 && want_h > 0) ? ((want_h > 2 ? want_h : 2) & ~1u) : dh;

        bool rotated = (fabs(tx.b) > 0.01 || fabs(tx.c) > 0.01 || tx.a < 0.0 || tx.d < 0.0);

        McutVideoReader *vr = [McutVideoReader new];
        vr.asset = asset;
        vr.vtrack = vt;
        vr.w = w;
        vr.h = h;
        vr.nv12 = nv12;
        vr.useComposition = rotated;

        if (!nv12 && mtl_dev_ptr) {
            id<MTLDevice> dev = (__bridge id<MTLDevice>)mtl_dev_ptr;
            CVMetalTextureCacheRef cache = NULL;
            if (CVMetalTextureCacheCreate(kCFAllocatorDefault, NULL, dev, NULL, &cache) == kCVReturnSuccess) {
                vr.texCache = cache;
            }
        }

        if (!start_reader_at(vr, 0)) {
            return NULL;
        }
        if (out_w) *out_w = vr.w;
        if (out_h) *out_h = vr.h;
        return (void *)CFBridgingRetain(vr);
    }
}

void mcut_vr_close(void *vr_ptr) {
    if (!vr_ptr) return;
    @autoreleasepool {
        McutVideoReader *vr = CFBridgingRelease(vr_ptr);
        if (vr.reader) [vr.reader cancelReading];
    }
}

int32_t mcut_vr_seek(void *vr_ptr, int64_t t_hns) {
    @autoreleasepool {
        if (!vr_ptr) return -1;
        McutVideoReader *vr = (__bridge McutVideoReader *)vr_ptr;
        return start_reader_at(vr, t_hns < 0 ? 0 : t_hns) ? 0 : -1;
    }
}

// Returns: 1 = frame read, 0 = EOF, <0 = error.
// If `want_cpu` is true, copies pixels into `out_buf` (must be >= w*h*4 for BGRA or w*h*3/2 for NV12).
// If `out_mtl_tex` is non-NULL and BGRA + GPU cache is active, sets `*out_mtl_tex` to a RETAINED id<MTLTexture>.
int32_t mcut_vr_next(
    void *vr_ptr,
    int64_t *out_ts_hns,
    int64_t *out_dur_hns,
    uint32_t *out_w,
    uint32_t *out_h,
    bool want_cpu,
    uint8_t *out_buf,
    size_t out_cap,
    void **out_mtl_tex
) {
    @autoreleasepool {
        if (!vr_ptr) return -1;
        McutVideoReader *vr = (__bridge McutVideoReader *)vr_ptr;
        if (out_mtl_tex) *out_mtl_tex = NULL;
        if (vr.eof || !vr.output) return 0;

        CMSampleBufferRef sb = [vr.output copyNextSampleBuffer];
        if (!sb) {
            vr.eof = true;
            return 0;
        }

        int64_t ts = cmtime_to_hns(CMSampleBufferGetPresentationTimeStamp(sb));
        int64_t dur = cmtime_to_hns(CMSampleBufferGetDuration(sb));
        if (dur <= 0) {
            float fps = vr.vtrack.nominalFrameRate;
            dur = (fps > 1.0f) ? (int64_t)llround((double)MCUT_HNS / (double)fps) : (MCUT_HNS / 30);
        }

        CVImageBufferRef pb = CMSampleBufferGetImageBuffer(sb);
        if (!pb) {
            CFRelease(sb);
            return -2;
        }

        uint32_t w = (uint32_t)CVPixelBufferGetWidth(pb);
        uint32_t h = (uint32_t)CVPixelBufferGetHeight(pb);
        vr.w = w;
        vr.h = h;
        if (out_ts_hns) *out_ts_hns = ts;
        if (out_dur_hns) *out_dur_hns = dur;
        if (out_w) *out_w = w;
        if (out_h) *out_h = h;

        // Zero-copy Metal texture from CVPixelBuffer
        if (!vr.nv12 && vr.texCache && out_mtl_tex) {
            if (vr.curMetalTex) {
                CFRelease(vr.curMetalTex);
                vr.curMetalTex = NULL;
            }
            CVMetalTextureRef mt = NULL;
            CVReturn r = CVMetalTextureCacheCreateTextureFromImage(
                kCFAllocatorDefault,
                vr.texCache,
                pb,
                NULL,
                MTLPixelFormatBGRA8Unorm,
                w,
                h,
                0,
                &mt
            );
            if (r == kCVReturnSuccess && mt) {
                vr.curMetalTex = mt;
                id<MTLTexture> tex = CVMetalTextureGetTexture(mt);
                if (tex) {
                    *out_mtl_tex = (void *)CFBridgingRetain(tex);
                }
            }
        }

        if (want_cpu && out_buf) {
            CVPixelBufferLockBaseAddress(pb, kCVPixelBufferLock_ReadOnly);
            if (vr.nv12) {
                size_t need = (size_t)w * (size_t)h * 3 / 2;
                if (out_cap >= need) {
                    const uint8_t *y_src = (const uint8_t *)CVPixelBufferGetBaseAddressOfPlane(pb, 0);
                    size_t y_stride = CVPixelBufferGetBytesPerRowOfPlane(pb, 0);
                    const uint8_t *uv_src = (const uint8_t *)CVPixelBufferGetBaseAddressOfPlane(pb, 1);
                    size_t uv_stride = CVPixelBufferGetBytesPerRowOfPlane(pb, 1);
                    for (uint32_t y = 0; y < h; y++) {
                        memcpy(out_buf + (size_t)y * w, y_src + (size_t)y * y_stride, w);
                    }
                    uint8_t *uv_dst = out_buf + (size_t)w * h;
                    for (uint32_t y = 0; y < h / 2; y++) {
                        memcpy(uv_dst + (size_t)y * w, uv_src + (size_t)y * uv_stride, w);
                    }
                }
            } else {
                size_t row = (size_t)w * 4;
                size_t need = row * (size_t)h;
                if (out_cap >= need) {
                    const uint8_t *src = (const uint8_t *)CVPixelBufferGetBaseAddress(pb);
                    size_t stride = CVPixelBufferGetBytesPerRow(pb);
                    for (uint32_t y = 0; y < h; y++) {
                        uint8_t *dst = out_buf + (size_t)y * row;
                        memcpy(dst, src + (size_t)y * stride, row);
                        for (size_t x = 3; x < row; x += 4) {
                            dst[x] = 255;
                        }
                    }
                }
            }
            CVPixelBufferUnlockBaseAddress(pb, kCVPixelBufferLock_ReadOnly);
        }

        CFRelease(sb);
        return 1;
    }
}

// ------------------------------------------------------------------ Audio decode (48 kHz stereo i16 PCM)

typedef void (*mcut_pcm_chunk_cb)(void *ctx, const int16_t *samples, size_t sample_count, int64_t pts_hns);

int32_t mcut_decode_audio_pcm(const char *path_cstr, mcut_pcm_chunk_cb cb, void *ctx) {
    @autoreleasepool {
        if (!path_cstr || !cb) return -1;
        NSURL *url = [NSURL fileURLWithPath:[NSString stringWithUTF8String:path_cstr]];
        AVURLAsset *asset = [AVURLAsset URLAssetWithURL:url
                                                options:@{AVURLAssetPreferPreciseDurationAndTimingKey: @YES}];
        NSArray<AVAssetTrack *> *atracks = [asset tracksWithMediaType:AVMediaTypeAudio];
        if (atracks.count == 0) return -2;

        NSError *err = nil;
        AVAssetReader *reader = [[AVAssetReader alloc] initWithAsset:asset error:&err];
        if (!reader || err) return -3;

        NSDictionary *settings = @{
            AVFormatIDKey: @(kAudioFormatLinearPCM),
            AVSampleRateKey: @48000.0,
            AVNumberOfChannelsKey: @2,
            AVLinearPCMBitDepthKey: @16,
            AVLinearPCMIsFloatKey: @NO,
            AVLinearPCMIsBigEndianKey: @NO,
            AVLinearPCMIsNonInterleaved: @NO,
        };
        AVAssetReaderTrackOutput *out = [AVAssetReaderTrackOutput assetReaderTrackOutputWithTrack:atracks[0]
                                                                                   outputSettings:settings];
        out.alwaysCopiesSampleData = NO;
        if (![reader canAddOutput:out]) return -4;
        [reader addOutput:out];
        if (![reader startReading]) return -5;

        while (true) {
            @autoreleasepool {
                CMSampleBufferRef sb = [out copyNextSampleBuffer];
                if (!sb) break;
                int64_t pts = cmtime_to_hns(CMSampleBufferGetPresentationTimeStamp(sb));
                CMBlockBufferRef bb = CMSampleBufferGetDataBuffer(sb);
                if (bb) {
                    size_t totalLen = CMBlockBufferGetDataLength(bb);
                    if (totalLen >= 2) {
                        char *dataPtr = NULL;
                        size_t lenAtOffset = 0;
                        if (CMBlockBufferGetDataPointer(bb, 0, &lenAtOffset, NULL, &dataPtr) == kCMBlockBufferNoErr && lenAtOffset >= totalLen && dataPtr) {
                            cb(ctx, (const int16_t *)dataPtr, totalLen / 2, pts);
                        } else {
                            void *tmp = malloc(totalLen);
                            if (tmp) {
                                if (CMBlockBufferCopyDataBytes(bb, 0, totalLen, tmp) == kCMBlockBufferNoErr) {
                                    cb(ctx, (const int16_t *)tmp, totalLen / 2, pts);
                                }
                                free(tmp);
                            }
                        }
                    }
                }
                CFRelease(sb);
            }
        }
        return (reader.status == AVAssetReaderStatusFailed) ? -6 : 0;
    }
}
