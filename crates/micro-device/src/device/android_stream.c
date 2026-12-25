#include <CoreGraphics/CoreGraphics.h>
#include <CoreMedia/CoreMedia.h>
#include <CoreVideo/CoreVideo.h>
#include <ImageIO/ImageIO.h>
#include <VideoToolbox/VideoToolbox.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

typedef struct {
    VTDecompressionSessionRef session;
    CMVideoFormatDescriptionRef format;
} Decoder;

typedef struct {
    CVPixelBufferRef image;
    OSStatus status;
} DecodedFrame;

static void receive_frame(void *context, void *frame_context, OSStatus status,
                          VTDecodeInfoFlags flags, CVImageBufferRef image,
                          CMTime timestamp, CMTime duration) {
    (void)context; (void)flags; (void)timestamp; (void)duration;
    DecodedFrame *frame = frame_context;
    frame->status = status;
    if (status == noErr && image) frame->image = CVPixelBufferRetain(image);
}

void micro_android_decoder_free(Decoder *decoder) {
    if (!decoder) return;
    if (decoder->session) {
        VTDecompressionSessionInvalidate(decoder->session);
        CFRelease(decoder->session);
    }
    if (decoder->format) CFRelease(decoder->format);
    free(decoder);
}

Decoder *micro_android_decoder_create(const uint8_t *sps, size_t sps_size,
                                     const uint8_t *pps, size_t pps_size) {
    Decoder *decoder = calloc(1, sizeof(*decoder));
    if (!decoder) return NULL;
    const uint8_t *parameters[] = {sps, pps};
    const size_t sizes[] = {sps_size, pps_size};
    OSStatus status = CMVideoFormatDescriptionCreateFromH264ParameterSets(
        kCFAllocatorDefault, 2, parameters, sizes, 4, &decoder->format);
    if (status != noErr) {
        micro_android_decoder_free(decoder);
        return NULL;
    }
    CMVideoDimensions dimensions = CMVideoFormatDescriptionGetDimensions(decoder->format);
    if (dimensions.width < 1 || dimensions.height < 1 ||
        dimensions.width > 4096 || dimensions.height > 4096) {
        micro_android_decoder_free(decoder);
        return NULL;
    }
    int32_t format = kCVPixelFormatType_32BGRA;
    CFNumberRef pixel_format = CFNumberCreate(kCFAllocatorDefault, kCFNumberSInt32Type, &format);
    if (!pixel_format) {
        micro_android_decoder_free(decoder);
        return NULL;
    }
    const void *keys[] = {kCVPixelBufferPixelFormatTypeKey};
    const void *values[] = {pixel_format};
    CFDictionaryRef attributes = CFDictionaryCreate(
        kCFAllocatorDefault, keys, values, 1, &kCFTypeDictionaryKeyCallBacks,
        &kCFTypeDictionaryValueCallBacks);
    CFRelease(pixel_format);
    if (!attributes) {
        micro_android_decoder_free(decoder);
        return NULL;
    }
    VTDecompressionOutputCallbackRecord callback = { receive_frame, NULL };
    status = VTDecompressionSessionCreate(kCFAllocatorDefault, decoder->format, NULL,
        attributes, &callback, &decoder->session);
    CFRelease(attributes);
    if (status != noErr) {
        micro_android_decoder_free(decoder);
        return NULL;
    }
    VTSessionSetProperty(decoder->session, kVTDecompressionPropertyKey_RealTime, kCFBooleanTrue);
    return decoder;
}

static CFDataRef encode_png(CVPixelBufferRef frame) {
    if (CVPixelBufferLockBaseAddress(frame, kCVPixelBufferLock_ReadOnly) != kCVReturnSuccess) {
        return NULL;
    }
    size_t width = CVPixelBufferGetWidth(frame);
    size_t height = CVPixelBufferGetHeight(frame);
    size_t stride = CVPixelBufferGetBytesPerRow(frame);
    void *base = CVPixelBufferGetBaseAddress(frame);
    CGColorSpaceRef space = CGColorSpaceCreateDeviceRGB();
    CGDataProviderRef pixels = base ? CGDataProviderCreateWithData(NULL, base, stride * height, NULL) : NULL;
    CGImageRef image = pixels && space ? CGImageCreate(width, height, 8, 32, stride,
        space, kCGBitmapByteOrder32Little | kCGImageAlphaNoneSkipFirst, pixels, NULL,
        false, kCGRenderingIntentDefault) : NULL;
    CFMutableDataRef png = image ? CFDataCreateMutable(kCFAllocatorDefault, 0) : NULL;
    CGImageDestinationRef output = png ? CGImageDestinationCreateWithData(png, CFSTR("public.png"), 1, NULL) : NULL;
    if (output) CGImageDestinationAddImage(output, image, NULL);
    bool success = output && CGImageDestinationFinalize(output);
    if (output) CFRelease(output);
    if (image) CGImageRelease(image);
    if (pixels) CGDataProviderRelease(pixels);
    if (space) CGColorSpaceRelease(space);
    CVPixelBufferUnlockBaseAddress(frame, kCVPixelBufferLock_ReadOnly);
    if (!success && png) CFRelease(png);
    return success ? png : NULL;
}

int32_t micro_android_decoder_frame(Decoder *decoder, const uint8_t *bytes,
                                   size_t size, uint8_t **png, size_t *png_size) {
    *png = NULL;
    *png_size = 0;
    CMBlockBufferRef block = NULL;
    OSStatus status = CMBlockBufferCreateWithMemoryBlock(kCFAllocatorDefault, NULL, size,
        kCFAllocatorDefault, NULL, 0, size, kCMBlockBufferAssureMemoryNowFlag, &block);
    if (status != noErr) return status;
    status = CMBlockBufferReplaceDataBytes(bytes, block, 0, size);
    CMSampleBufferRef sample = NULL;
    if (status == noErr) status = CMSampleBufferCreateReady(kCFAllocatorDefault, block,
        decoder->format, 1, 0, NULL, 1, &size, &sample);
    CFRelease(block);
    if (status != noErr) return status;
    DecodedFrame frame = {0};
    status = VTDecompressionSessionDecodeFrame(decoder->session, sample, 0, &frame, NULL);
    CFRelease(sample);
    if (status == noErr) status = frame.status;
    CFDataRef encoded = status == noErr && frame.image ? encode_png(frame.image) : NULL;
    if (frame.image) CVPixelBufferRelease(frame.image);
    if (!encoded) return status != noErr ? status : -1;
    size_t length = CFDataGetLength(encoded);
    uint8_t *copy = malloc(length);
    if (copy) memcpy(copy, CFDataGetBytePtr(encoded), length);
    CFRelease(encoded);
    if (!copy) return -1;
    *png = copy;
    *png_size = length;
    return noErr;
}

void micro_android_buffer_free(void *ptr) {
    free(ptr);
}
