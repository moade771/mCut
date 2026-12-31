#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#include <stdint.h>
#include <stddef.h>
#include <stdbool.h>
#include <string.h>

static MTLPixelFormat map_pixel_format(uint32_t fmt) {
    switch (fmt) {
        case 0: return MTLPixelFormatBGRA8Unorm;
        case 1: return MTLPixelFormatR8Unorm;
        case 2: return MTLPixelFormatRG8Unorm;
        case 3: return MTLPixelFormatRGBA8Unorm;
        default: return MTLPixelFormatBGRA8Unorm;
    }
}

static uint32_t unmap_pixel_format(MTLPixelFormat fmt) {
    switch (fmt) {
        case MTLPixelFormatBGRA8Unorm: return 0;
        case MTLPixelFormatR8Unorm: return 1;
        case MTLPixelFormatRG8Unorm: return 2;
        case MTLPixelFormatRGBA8Unorm: return 3;
        default: return 0;
    }
}

void *mcut_mtl_default_device(void) {
    @autoreleasepool {
        id<MTLDevice> dev = MTLCreateSystemDefaultDevice();
        if (!dev) return NULL;
        return (void *)CFBridgingRetain(dev);
    }
}

void *mcut_mtl_retain(void *obj) {
    if (!obj) return NULL;
    CFRetain((CFTypeRef)obj);
    return obj;
}

void mcut_mtl_release(void *obj) {
    if (!obj) return;
    CFRelease((CFTypeRef)obj);
}

void *mcut_mtl_new_queue(void *dev_ptr) {
    @autoreleasepool {
        if (!dev_ptr) return NULL;
        id<MTLDevice> dev = (__bridge id<MTLDevice>)dev_ptr;
        id<MTLCommandQueue> q = [dev newCommandQueue];
        if (!q) return NULL;
        return (void *)CFBridgingRetain(q);
    }
}

void *mcut_mtl_new_sampler(void *dev_ptr) {
    @autoreleasepool {
        if (!dev_ptr) return NULL;
        id<MTLDevice> dev = (__bridge id<MTLDevice>)dev_ptr;
        MTLSamplerDescriptor *sd = [MTLSamplerDescriptor new];
        sd.minFilter = MTLSamplerMinMagFilterLinear;
        sd.magFilter = MTLSamplerMinMagFilterLinear;
        sd.mipFilter = MTLSamplerMipFilterNotMipmapped;
        sd.sAddressMode = MTLSamplerAddressModeClampToEdge;
        sd.tAddressMode = MTLSamplerAddressModeClampToEdge;
        sd.rAddressMode = MTLSamplerAddressModeClampToEdge;
        id<MTLSamplerState> smp = [dev newSamplerStateWithDescriptor:sd];
        if (!smp) return NULL;
        return (void *)CFBridgingRetain(smp);
    }
}

void *mcut_mtl_new_texture(void *dev_ptr, uint32_t w, uint32_t h, uint32_t fmt, bool render_target) {
    @autoreleasepool {
        if (!dev_ptr || w == 0 || h == 0) return NULL;
        id<MTLDevice> dev = (__bridge id<MTLDevice>)dev_ptr;
        MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:map_pixel_format(fmt)
                                                                                      width:w
                                                                                     height:h
                                                                                  mipmapped:NO];
        td.usage = MTLTextureUsageShaderRead | (render_target ? MTLTextureUsageRenderTarget : 0);
        if (@available(macOS 10.15, *)) {
            td.storageMode = dev.hasUnifiedMemory ? MTLStorageModeShared : MTLStorageModeManaged;
        } else {
            td.storageMode = MTLStorageModeManaged;
        }
        id<MTLTexture> tex = [dev newTextureWithDescriptor:td];
        if (!tex) return NULL;
        return (void *)CFBridgingRetain(tex);
    }
}

void mcut_mtl_upload_texture(void *tex_ptr, const uint8_t *data, uint32_t w, uint32_t h, uint32_t bytes_per_row) {
    @autoreleasepool {
        if (!tex_ptr || !data || w == 0 || h == 0) return;
        id<MTLTexture> tex = (__bridge id<MTLTexture>)tex_ptr;
        MTLRegion region = MTLRegionMake2D(0, 0, w, h);
        [tex replaceRegion:region mipmapLevel:0 withBytes:data bytesPerRow:bytes_per_row];
    }
}

void mcut_mtl_tex_info(void *tex_ptr, uint32_t *w, uint32_t *h, uint32_t *fmt) {
    if (!tex_ptr) return;
    id<MTLTexture> tex = (__bridge id<MTLTexture>)tex_ptr;
    if (w) *w = (uint32_t)tex.width;
    if (h) *h = (uint32_t)tex.height;
    if (fmt) *fmt = unmap_pixel_format(tex.pixelFormat);
}

void mcut_mtl_copy_texture(void *queue_ptr, void *src_ptr, void *dst_ptr) {
    @autoreleasepool {
        if (!queue_ptr || !src_ptr || !dst_ptr) return;
        id<MTLCommandQueue> q = (__bridge id<MTLCommandQueue>)queue_ptr;
        id<MTLTexture> src = (__bridge id<MTLTexture>)src_ptr;
        id<MTLTexture> dst = (__bridge id<MTLTexture>)dst_ptr;
        id<MTLCommandBuffer> cb = [q commandBuffer];
        id<MTLBlitCommandEncoder> blit = [cb blitCommandEncoder];
        NSUInteger w = MIN(src.width, dst.width);
        NSUInteger h = MIN(src.height, dst.height);
        [blit copyFromTexture:src
                  sourceSlice:0
                  sourceLevel:0
                 sourceOrigin:MTLOriginMake(0, 0, 0)
                   sourceSize:MTLSizeMake(w, h, 1)
                    toTexture:dst
             destinationSlice:0
             destinationLevel:0
            destinationOrigin:MTLOriginMake(0, 0, 0)];
        [blit endEncoding];
        [cb commit];
        [cb waitUntilCompleted];
    }
}

void *mcut_mtl_compile_library(void *dev_ptr, const char *src_cstr, char *err_buf, size_t err_cap) {
    @autoreleasepool {
        if (!dev_ptr || !src_cstr) return NULL;
        id<MTLDevice> dev = (__bridge id<MTLDevice>)dev_ptr;
        NSString *source = [NSString stringWithUTF8String:src_cstr];
        if (!source) {
            if (err_buf && err_cap > 0) snprintf(err_buf, err_cap, "invalid UTF-8 in shader source");
            return NULL;
        }
        MTLCompileOptions *opts = [MTLCompileOptions new];
        opts.fastMathEnabled = YES;
        NSError *err = nil;
        id<MTLLibrary> lib = [dev newLibraryWithSource:source options:opts error:&err];
        if (!lib) {
            if (err_buf && err_cap > 0) {
                const char *msg = err ? [[err localizedDescription] UTF8String] : "unknown Metal compile error";
                snprintf(err_buf, err_cap, "%s", msg ? msg : "unknown Metal compile error");
            }
            return NULL;
        }
        return (void *)CFBridgingRetain(lib);
    }
}

void *mcut_mtl_new_pipeline(
    void *dev_ptr,
    void *vs_lib_ptr,
    const char *vs_name,
    void *fs_lib_ptr,
    const char *fs_name,
    uint32_t fmt,
    int32_t blend_mode,
    char *err_buf,
    size_t err_cap
) {
    @autoreleasepool {
        if (!dev_ptr || !vs_lib_ptr || !fs_lib_ptr || !vs_name || !fs_name) return NULL;
        id<MTLDevice> dev = (__bridge id<MTLDevice>)dev_ptr;
        id<MTLLibrary> vs_lib = (__bridge id<MTLLibrary>)vs_lib_ptr;
        id<MTLLibrary> fs_lib = (__bridge id<MTLLibrary>)fs_lib_ptr;
        id<MTLFunction> vf = [vs_lib newFunctionWithName:[NSString stringWithUTF8String:vs_name]];
        id<MTLFunction> ff = [fs_lib newFunctionWithName:[NSString stringWithUTF8String:fs_name]];
        if (!vf || !ff) {
            if (err_buf && err_cap > 0) {
                snprintf(err_buf, err_cap, "missing shader entry point (%s / %s)", vs_name, fs_name);
            }
            return NULL;
        }
        MTLRenderPipelineDescriptor *desc = [MTLRenderPipelineDescriptor new];
        desc.vertexFunction = vf;
        desc.fragmentFunction = ff;
        MTLRenderPipelineColorAttachmentDescriptor *att = desc.colorAttachments[0];
        att.pixelFormat = map_pixel_format(fmt);

        if (blend_mode >= 0) {
            att.blendingEnabled = YES;
            att.sourceAlphaBlendFactor = MTLBlendFactorOne;
            att.destinationAlphaBlendFactor = MTLBlendFactorOneMinusSourceAlpha;
            att.alphaBlendOperation = MTLBlendOperationAdd;
            switch (blend_mode) {
                case 0: // Normal (premultiplied over)
                    att.sourceRGBBlendFactor = MTLBlendFactorOne;
                    att.destinationRGBBlendFactor = MTLBlendFactorOneMinusSourceAlpha;
                    att.rgbBlendOperation = MTLBlendOperationAdd;
                    break;
                case 1: // Lighten
                    att.sourceRGBBlendFactor = MTLBlendFactorOne;
                    att.destinationRGBBlendFactor = MTLBlendFactorOne;
                    att.rgbBlendOperation = MTLBlendOperationMax;
                    break;
                case 2: // Add
                    att.sourceRGBBlendFactor = MTLBlendFactorOne;
                    att.destinationRGBBlendFactor = MTLBlendFactorOne;
                    att.rgbBlendOperation = MTLBlendOperationAdd;
                    break;
                case 3: // Multiply
                    att.sourceRGBBlendFactor = MTLBlendFactorDestinationColor;
                    att.destinationRGBBlendFactor = MTLBlendFactorOneMinusSourceAlpha;
                    att.rgbBlendOperation = MTLBlendOperationAdd;
                    break;
                case 4: // Screen
                default:
                    att.sourceRGBBlendFactor = MTLBlendFactorOne;
                    att.destinationRGBBlendFactor = MTLBlendFactorOneMinusSourceColor;
                    att.rgbBlendOperation = MTLBlendOperationAdd;
                    break;
            }
        } else {
            att.blendingEnabled = NO;
        }

        NSError *err = nil;
        id<MTLRenderPipelineState> pso = [dev newRenderPipelineStateWithDescriptor:desc error:&err];
        if (!pso) {
            if (err_buf && err_cap > 0) {
                const char *msg = err ? [[err localizedDescription] UTF8String] : "pipeline error";
                snprintf(err_buf, err_cap, "%s", msg ? msg : "pipeline error");
            }
            return NULL;
        }
        return (void *)CFBridgingRetain(pso);
    }
}

static id<MTLCommandBuffer> ensure_cmd_buf(void *queue_ptr, void **cmd_buf_slot) {
    if (*cmd_buf_slot) {
        return (__bridge id<MTLCommandBuffer>)(*cmd_buf_slot);
    }
    id<MTLCommandQueue> q = (__bridge id<MTLCommandQueue>)queue_ptr;
    id<MTLCommandBuffer> cb = [q commandBuffer];
    *cmd_buf_slot = (void *)CFBridgingRetain(cb);
    return cb;
}

void mcut_mtl_clear(void *queue_ptr, void **cmd_buf_slot, void *dst_ptr, float r, float g, float b, float a) {
    @autoreleasepool {
        if (!queue_ptr || !cmd_buf_slot || !dst_ptr) return;
        id<MTLCommandBuffer> cb = ensure_cmd_buf(queue_ptr, cmd_buf_slot);
        id<MTLTexture> dst = (__bridge id<MTLTexture>)dst_ptr;
        MTLRenderPassDescriptor *rpd = [MTLRenderPassDescriptor renderPassDescriptor];
        rpd.colorAttachments[0].texture = dst;
        rpd.colorAttachments[0].loadAction = MTLLoadActionClear;
        rpd.colorAttachments[0].storeAction = MTLStoreActionStore;
        rpd.colorAttachments[0].clearColor = MTLClearColorMake(r, g, b, a);
        id<MTLRenderCommandEncoder> enc = [cb renderCommandEncoderWithDescriptor:rpd];
        [enc endEncoding];
    }
}

void mcut_mtl_draw_pass(
    void *queue_ptr,
    void **cmd_buf_slot,
    void *pso_ptr,
    void *smp_ptr,
    void *dst_ptr,
    uint32_t vp_w,
    uint32_t vp_h,
    void *tex0_ptr,
    void *tex1_ptr,
    const void *params,
    size_t params_len,
    const void *fx_params,
    size_t fx_len
) {
    @autoreleasepool {
        if (!queue_ptr || !cmd_buf_slot || !pso_ptr || !smp_ptr || !dst_ptr) return;
        id<MTLCommandBuffer> cb = ensure_cmd_buf(queue_ptr, cmd_buf_slot);
        id<MTLRenderPipelineState> pso = (__bridge id<MTLRenderPipelineState>)pso_ptr;
        id<MTLSamplerState> smp = (__bridge id<MTLSamplerState>)smp_ptr;
        id<MTLTexture> dst = (__bridge id<MTLTexture>)dst_ptr;

        MTLRenderPassDescriptor *rpd = [MTLRenderPassDescriptor renderPassDescriptor];
        rpd.colorAttachments[0].texture = dst;
        rpd.colorAttachments[0].loadAction = MTLLoadActionLoad;
        rpd.colorAttachments[0].storeAction = MTLStoreActionStore;

        id<MTLRenderCommandEncoder> enc = [cb renderCommandEncoderWithDescriptor:rpd];
        MTLViewport vp = { 0.0, 0.0, (double)vp_w, (double)vp_h, 0.0, 1.0 };
        [enc setViewport:vp];
        [enc setRenderPipelineState:pso];
        if (params && params_len > 0) {
            [enc setVertexBytes:params length:params_len atIndex:0];
            [enc setFragmentBytes:params length:params_len atIndex:0];
        }
        if (fx_params && fx_len > 0) {
            [enc setFragmentBytes:fx_params length:fx_len atIndex:1];
        }
        [enc setFragmentSamplerState:smp atIndex:0];
        if (tex0_ptr) {
            [enc setFragmentTexture:(__bridge id<MTLTexture>)tex0_ptr atIndex:0];
        }
        if (tex1_ptr) {
            [enc setFragmentTexture:(__bridge id<MTLTexture>)tex1_ptr atIndex:1];
        }
        [enc drawPrimitives:MTLPrimitiveTypeTriangleStrip vertexStart:0 vertexCount:4];
        [enc endEncoding];
    }
}

void mcut_mtl_flush(void **cmd_buf_slot) {
    @autoreleasepool {
        if (!cmd_buf_slot || !*cmd_buf_slot) return;
        id<MTLCommandBuffer> cb = CFBridgingRelease(*cmd_buf_slot);
        *cmd_buf_slot = NULL;
        [cb commit];
        [cb waitUntilCompleted];
    }
}

void mcut_mtl_flush_and_read(
    void *queue_ptr,
    void **cmd_buf_slot,
    void *tex_ptr,
    uint32_t w,
    uint32_t h,
    uint32_t bpp,
    uint8_t *out,
    size_t out_len
) {
    @autoreleasepool {
        if (!tex_ptr || !out || w == 0 || h == 0) return;
        id<MTLTexture> tex = (__bridge id<MTLTexture>)tex_ptr;
        if (tex.storageMode == MTLStorageModeManaged && queue_ptr && cmd_buf_slot) {
            id<MTLCommandBuffer> cb = ensure_cmd_buf(queue_ptr, cmd_buf_slot);
            id<MTLBlitCommandEncoder> blit = [cb blitCommandEncoder];
            [blit synchronizeResource:tex];
            [blit endEncoding];
        }
        if (cmd_buf_slot && *cmd_buf_slot) {
            mcut_mtl_flush(cmd_buf_slot);
        }
        size_t row = (size_t)w * (size_t)bpp;
        size_t need = row * (size_t)h;
        if (out_len < need) return;
        MTLRegion region = MTLRegionMake2D(0, 0, w, h);
        [tex getBytes:out bytesPerRow:row fromRegion:region mipmapLevel:0];
    }
}
