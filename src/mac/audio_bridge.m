#import <Foundation/Foundation.h>
#import <AudioToolbox/AudioToolbox.h>
#include <stdint.h>
#include <stddef.h>
#include <stdbool.h>
#include <stdlib.h>
#include <string.h>

typedef void (*mcut_audio_fill_cb)(void *user_ctx, int16_t *out_stereo_pcm, uint32_t frame_count);

static const int NUM_BUFS = 4;
static const uint32_t BUF_FRAMES = 1024; // ~21.3 ms at 48 kHz

typedef struct McutAudioOut {
    AudioQueueRef queue;
    AudioQueueBufferRef bufs[4];
    mcut_audio_fill_cb cb;
    void *user_ctx;
    bool running;
} McutAudioOut;

static void aq_callback(void *inUserData, AudioQueueRef inAQ, AudioQueueBufferRef inBuffer) {
    McutAudioOut *ao = (McutAudioOut *)inUserData;
    if (!ao || !ao->running) return;
    int16_t *dst = (int16_t *)inBuffer->mAudioData;
    if (ao->cb) {
        ao->cb(ao->user_ctx, dst, BUF_FRAMES);
    } else {
        memset(dst, 0, BUF_FRAMES * 4);
    }
    inBuffer->mAudioDataByteSize = BUF_FRAMES * 4;
    AudioQueueEnqueueBuffer(inAQ, inBuffer, 0, NULL);
}

void *mcut_audio_open(mcut_audio_fill_cb cb, void *user_ctx) {
    McutAudioOut *ao = (McutAudioOut *)calloc(1, sizeof(McutAudioOut));
    if (!ao) return NULL;
    ao->cb = cb;
    ao->user_ctx = user_ctx;

    AudioStreamBasicDescription fmt;
    memset(&fmt, 0, sizeof(fmt));
    fmt.mSampleRate = 48000.0;
    fmt.mFormatID = kAudioFormatLinearPCM;
    fmt.mFormatFlags = kLinearPCMFormatFlagIsSignedInteger | kLinearPCMFormatFlagIsPacked;
    fmt.mBitsPerChannel = 16;
    fmt.mChannelsPerFrame = 2;
    fmt.mBytesPerFrame = 4;
    fmt.mFramesPerPacket = 1;
    fmt.mBytesPerPacket = 4;

    OSStatus st = AudioQueueNewOutput(&fmt, aq_callback, ao, NULL, NULL, 0, &ao->queue);
    if (st != noErr || !ao->queue) {
        free(ao);
        return NULL;
    }
    for (int i = 0; i < NUM_BUFS; i++) {
        st = AudioQueueAllocateBuffer(ao->queue, BUF_FRAMES * 4, &ao->bufs[i]);
        if (st != noErr) {
            AudioQueueDispose(ao->queue, true);
            free(ao);
            return NULL;
        }
    }
    return ao;
}

int32_t mcut_audio_start(void *ptr) {
    McutAudioOut *ao = (McutAudioOut *)ptr;
    if (!ao || !ao->queue) return -1;
    ao->running = true;
    for (int i = 0; i < NUM_BUFS; i++) {
        aq_callback(ao, ao->queue, ao->bufs[i]);
    }
    OSStatus st = AudioQueueStart(ao->queue, NULL);
    if (st != noErr) {
        ao->running = false;
        return (int32_t)st;
    }
    return 0;
}

void mcut_audio_stop(void *ptr) {
    McutAudioOut *ao = (McutAudioOut *)ptr;
    if (!ao || !ao->queue) return;
    ao->running = false;
    AudioQueueStop(ao->queue, true);
    AudioQueueReset(ao->queue);
}

// Returns frames played since start, or -1 if not yet started.
int64_t mcut_audio_played_frames(void *ptr) {
    McutAudioOut *ao = (McutAudioOut *)ptr;
    if (!ao || !ao->queue || !ao->running) return -1;
    AudioTimeStamp ts;
    memset(&ts, 0, sizeof(ts));
    OSStatus st = AudioQueueGetCurrentTime(ao->queue, NULL, &ts, NULL);
    if (st != noErr || !(ts.mFlags & kAudioTimeStampSampleTimeValid)) return -1;
    return (int64_t)ts.mSampleTime;
}

void mcut_audio_close(void *ptr) {
    McutAudioOut *ao = (McutAudioOut *)ptr;
    if (!ao) return;
    ao->running = false;
    if (ao->queue) {
        AudioQueueStop(ao->queue, true);
        AudioQueueDispose(ao->queue, true);
    }
    free(ao);
}
