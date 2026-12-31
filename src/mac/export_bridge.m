#import <Foundation/Foundation.h>
#import <AVFoundation/AVFoundation.h>
#import <CoreMedia/CoreMedia.h>
#import <CoreVideo/CoreVideo.h>
#import <AudioToolbox/AudioToolbox.h>
#include <stdint.h>
#include <stddef.h>
#include <stdbool.h>
#include <string.h>

static const int64_t MCUT_HNS = 10000000LL;

@interface McutMp4Writer : NSObject
@property (nonatomic, strong) AVAssetWriter *writer;
@property (nonatomic, strong) AVAssetWriterInput *vInput;
@property (nonatomic, strong) AVAssetWriterInputPixelBufferAdaptor *vAdaptor;
@property (nonatomic, strong) AVAssetWriterInput *aInput;
@property (nonatomic, assign) CMAudioFormatDescriptionRef aFmt;
@property (nonatomic, assign) uint32_t w;
@property (nonatomic, assign) uint32_t h;
@property (nonatomic, assign) bool started;
@property (nonatomic, assign) bool vDone;
@property (nonatomic, assign) bool aDone;
@end

@implementation McutMp4Writer
- (void)dealloc {
    if (_aFmt) {
        CFRelease(_aFmt);
        _aFmt = NULL;
    }
}
@end

void *mcut_writer_open(
    const char *path_cstr,
    uint32_t w,
    uint32_t h,
    uint32_t fps,
    uint32_t bitrate,
    bool has_audio,
    char *err_buf,
    size_t err_cap
) {
    @autoreleasepool {
        if (!path_cstr || w < 2 || h < 2) return NULL;
        NSURL *url = [NSURL fileURLWithPath:[NSString stringWithUTF8String:path_cstr]];
        [[NSFileManager defaultManager] removeItemAtURL:url error:nil];

        NSError *err = nil;
        AVAssetWriter *writer = [[AVAssetWriter alloc] initWithURL:url fileType:AVFileTypeMPEG4 error:&err];
        if (!writer || err) {
            if (err_buf && err_cap > 0) snprintf(err_buf, err_cap, "%s", err ? [[err localizedDescription] UTF8String] : "writer init failed");
            return NULL;
        }

        NSDictionary *vComp = @{
            AVVideoAverageBitRateKey: @(bitrate > 0 ? bitrate : 8000000),
            AVVideoMaxKeyFrameIntervalKey: @(fps > 0 ? fps : 30),
            AVVideoProfileLevelKey: AVVideoProfileLevelH264HighAutoLevel,
        };
        NSDictionary *vSettings = @{
            AVVideoCodecKey: AVVideoCodecTypeH264,
            AVVideoWidthKey: @(w),
            AVVideoHeightKey: @(h),
            AVVideoCompressionPropertiesKey: vComp,
        };
        AVAssetWriterInput *vInput = [AVAssetWriterInput assetWriterInputWithMediaType:AVMediaTypeVideo outputSettings:vSettings];
        vInput.expectsMediaDataInRealTime = NO;

        NSDictionary *pbAttrs = @{
            (NSString *)kCVPixelBufferPixelFormatTypeKey: @(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange),
            (NSString *)kCVPixelBufferWidthKey: @(w),
            (NSString *)kCVPixelBufferHeightKey: @(h),
        };
        AVAssetWriterInputPixelBufferAdaptor *adaptor = [AVAssetWriterInputPixelBufferAdaptor assetWriterInputPixelBufferAdaptorWithAssetWriterInput:vInput
                                                                                                                         sourcePixelBufferAttributes:pbAttrs];
        if (![writer canAddInput:vInput]) {
            if (err_buf && err_cap > 0) snprintf(err_buf, err_cap, "cannot add H.264 video stream");
            return NULL;
        }
        [writer addInput:vInput];

        AVAssetWriterInput *aInput = nil;
        CMAudioFormatDescriptionRef aFmt = NULL;
        if (has_audio) {
            NSDictionary *aSettings = @{
                AVFormatIDKey: @(kAudioFormatMPEG4AAC),
                AVSampleRateKey: @48000.0,
                AVNumberOfChannelsKey: @2,
                AVEncoderBitRateKey: @192000,
            };
            aInput = [AVAssetWriterInput assetWriterInputWithMediaType:AVMediaTypeAudio outputSettings:aSettings];
            aInput.expectsMediaDataInRealTime = NO;
            if (![writer canAddInput:aInput]) {
                if (err_buf && err_cap > 0) snprintf(err_buf, err_cap, "cannot add AAC audio stream");
                return NULL;
            }
            [writer addInput:aInput];

            AudioStreamBasicDescription asbd;
            memset(&asbd, 0, sizeof(asbd));
            asbd.mSampleRate = 48000.0;
            asbd.mFormatID = kAudioFormatLinearPCM;
            asbd.mFormatFlags = kLinearPCMFormatFlagIsSignedInteger | kLinearPCMFormatFlagIsPacked;
            asbd.mBitsPerChannel = 16;
            asbd.mChannelsPerFrame = 2;
            asbd.mBytesPerFrame = 4;
            asbd.mFramesPerPacket = 1;
            asbd.mBytesPerPacket = 4;
            CMAudioFormatDescriptionCreate(kCFAllocatorDefault, &asbd, 0, NULL, 0, NULL, NULL, &aFmt);
        }

        if (![writer startWriting]) {
            if (err_buf && err_cap > 0) {
                snprintf(err_buf, err_cap, "%s", writer.error ? [[writer.error localizedDescription] UTF8String] : "startWriting failed");
            }
            if (aFmt) CFRelease(aFmt);
            return NULL;
        }
        [writer startSessionAtSourceTime:kCMTimeZero];

        McutMp4Writer *mw = [McutMp4Writer new];
        mw.writer = writer;
        mw.vInput = vInput;
        mw.vAdaptor = adaptor;
        mw.aInput = aInput;
        mw.aFmt = aFmt;
        mw.w = w;
        mw.h = h;
        mw.started = true;
        return (void *)CFBridgingRetain(mw);
    }
}

int32_t mcut_writer_video_ready(void *ptr) {
    if (!ptr) return 0;
    McutMp4Writer *mw = (__bridge McutMp4Writer *)ptr;
    return (mw.writer.status == AVAssetWriterStatusWriting && mw.vInput.isReadyForMoreMediaData) ? 1 : 0;
}

int32_t mcut_writer_audio_ready(void *ptr) {
    if (!ptr) return 0;
    McutMp4Writer *mw = (__bridge McutMp4Writer *)ptr;
    return (mw.writer.status == AVAssetWriterStatusWriting && mw.aInput && mw.aInput.isReadyForMoreMediaData) ? 1 : 0;
}

int32_t mcut_writer_status_ok(void *ptr) {
    if (!ptr) return 0;
    McutMp4Writer *mw = (__bridge McutMp4Writer *)ptr;
    return (mw.writer.status == AVAssetWriterStatusWriting) ? 1 : 0;
}

void mcut_writer_mark_video_done(void *ptr) {
    if (!ptr) return;
    McutMp4Writer *mw = (__bridge McutMp4Writer *)ptr;
    if (!mw.vDone) {
        [mw.vInput markAsFinished];
        mw.vDone = true;
    }
}

void mcut_writer_mark_audio_done(void *ptr) {
    if (!ptr) return;
    McutMp4Writer *mw = (__bridge McutMp4Writer *)ptr;
    if (mw.aInput && !mw.aDone) {
        [mw.aInput markAsFinished];
        mw.aDone = true;
    }
}

int32_t mcut_writer_write_nv12(void *ptr, const uint8_t *nv12, uint32_t w, uint32_t h, int64_t pts_hns) {
    @autoreleasepool {
        if (!ptr || !nv12) return -1;
        McutMp4Writer *mw = (__bridge McutMp4Writer *)ptr;
        if (mw.writer.status != AVAssetWriterStatusWriting) return -2;

        while (!mw.vInput.isReadyForMoreMediaData) {
            if (mw.writer.status != AVAssetWriterStatusWriting) return -2;
            usleep(1000);
        }

        CVPixelBufferRef pb = NULL;
        CVPixelBufferPoolRef pool = mw.vAdaptor.pixelBufferPool;
        CVReturn cr;
        if (pool) {
            cr = CVPixelBufferPoolCreatePixelBuffer(kCFAllocatorDefault, pool, &pb);
        } else {
            cr = CVPixelBufferCreate(kCFAllocatorDefault, w, h, kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange, NULL, &pb);
        }
        if (cr != kCVReturnSuccess || !pb) return -3;

        CVPixelBufferLockBaseAddress(pb, 0);
        uint8_t *y_dst = (uint8_t *)CVPixelBufferGetBaseAddressOfPlane(pb, 0);
        size_t y_stride = CVPixelBufferGetBytesPerRowOfPlane(pb, 0);
        uint8_t *uv_dst = (uint8_t *)CVPixelBufferGetBaseAddressOfPlane(pb, 1);
        size_t uv_stride = CVPixelBufferGetBytesPerRowOfPlane(pb, 1);
        for (uint32_t y = 0; y < h; y++) {
            memcpy(y_dst + (size_t)y * y_stride, nv12 + (size_t)y * w, w);
        }
        const uint8_t *uv_src = nv12 + (size_t)w * h;
        for (uint32_t y = 0; y < h / 2; y++) {
            memcpy(uv_dst + (size_t)y * uv_stride, uv_src + (size_t)y * w, w);
        }
        CVPixelBufferUnlockBaseAddress(pb, 0);

        CMTime pts = CMTimeMake(pts_hns, (int32_t)MCUT_HNS);
        BOOL ok = [mw.vAdaptor appendPixelBuffer:pb withPresentationTime:pts];
        CVPixelBufferRelease(pb);
        return ok ? 0 : -4;
    }
}

int32_t mcut_writer_write_pcm(void *ptr, const int16_t *pcm, uint32_t frames, int64_t pts_hns) {
    @autoreleasepool {
        if (!ptr || !pcm || frames == 0) return 0;
        McutMp4Writer *mw = (__bridge McutMp4Writer *)ptr;
        if (!mw.aInput || !mw.aFmt) return 0;
        if (mw.writer.status != AVAssetWriterStatusWriting) return -2;

        while (!mw.aInput.isReadyForMoreMediaData) {
            if (mw.writer.status != AVAssetWriterStatusWriting) return -2;
            usleep(1000);
        }

        size_t byteLen = (size_t)frames * 4;
        CMBlockBufferRef bb = NULL;
        OSStatus st = CMBlockBufferCreateWithMemoryBlock(kCFAllocatorDefault, NULL, byteLen, kCFAllocatorDefault, NULL, 0, byteLen, 0, &bb);
        if (st != kCMBlockBufferNoErr || !bb) return -3;
        st = CMBlockBufferReplaceDataBytes(pcm, bb, 0, byteLen);
        if (st != kCMBlockBufferNoErr) {
            CFRelease(bb);
            return -4;
        }

        CMSampleTimingInfo timing;
        timing.duration = CMTimeMake(1, 48000);
        timing.presentationTimeStamp = CMTimeMake(pts_hns, (int32_t)MCUT_HNS);
        timing.decodeTimeStamp = kCMTimeInvalid;

        size_t sampleSize = 4;
        CMSampleBufferRef sb = NULL;
        st = CMSampleBufferCreate(
            kCFAllocatorDefault,
            bb,
            true,
            NULL,
            NULL,
            mw.aFmt,
            (CMItemCount)frames,
            1,
            &timing,
            1,
            &sampleSize,
            &sb
        );
        CFRelease(bb);
        if (st != noErr || !sb) return -5;

        BOOL ok = [mw.aInput appendSampleBuffer:sb];
        CFRelease(sb);
        return ok ? 0 : -6;
    }
}

int32_t mcut_writer_finish(void *ptr, char *err_buf, size_t err_cap) {
    @autoreleasepool {
        if (!ptr) return -1;
        McutMp4Writer *mw = CFBridgingRelease(ptr);
        if (!mw.vDone) {
            [mw.vInput markAsFinished];
            mw.vDone = true;
        }
        if (mw.aInput && !mw.aDone) {
            [mw.aInput markAsFinished];
            mw.aDone = true;
        }

        dispatch_semaphore_t sem = dispatch_semaphore_create(0);
        [mw.writer finishWritingWithCompletionHandler:^{
            dispatch_semaphore_signal(sem);
        }];
        dispatch_semaphore_wait(sem, DISPATCH_TIME_FOREVER);

        if (mw.writer.status != AVAssetWriterStatusCompleted) {
            if (err_buf && err_cap > 0) {
                snprintf(err_buf, err_cap, "%s", mw.writer.error ? [[mw.writer.error localizedDescription] UTF8String] : "finishWriting failed");
            }
            return -2;
        }
        return 0;
    }
}

void mcut_writer_cancel(void *ptr) {
    @autoreleasepool {
        if (!ptr) return;
        McutMp4Writer *mw = CFBridgingRelease(ptr);
        [mw.writer cancelWriting];
    }
}
