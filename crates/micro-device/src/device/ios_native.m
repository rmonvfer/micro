#import <CoreImage/CoreImage.h>
#import <Foundation/Foundation.h>
#import <IOSurface/IOSurface.h>
#import <ImageIO/ImageIO.h>
#import <objc/message.h>
#import <xpc/xpc.h>
#import <dlfcn.h>
#import <mach/mach.h>
#import <math.h>
#import <stdatomic.h>

typedef xpc_endpoint_t (*SimEndpoint)(mach_port_t, uint64_t, uint64_t);
typedef void (*SimDirection)(xpc_connection_t);

static const char *digitizer = "com.apple.coredevice.feature.remote.hid.digitizer";

static int fail(NSString *reason) {
    fprintf(stderr, "%s\n", reason.UTF8String);
    return 1;
}

static id get(id object, NSString *name) {
    SEL selector = NSSelectorFromString(name);
    if (![object respondsToSelector:selector]) return nil;
    return ((id (*)(id, SEL))objc_msgSend)(object, selector);
}

static id errorCall(id object, NSString *name, NSError **error) {
    SEL selector = NSSelectorFromString(name);
    if (![object respondsToSelector:selector]) return nil;
    return ((id (*)(id, SEL, NSError **))objc_msgSend)(object, selector, error);
}

static BOOL loadSimulator(NSString *developer) {
    if (!dlopen("/Library/Developer/PrivateFrameworks/CoreSimulator.framework/CoreSimulator", RTLD_NOW | RTLD_GLOBAL)) {
        return NO;
    }
    NSString *bundle = developer.stringByDeletingLastPathComponent;
    for (NSString *framework in @[
        [bundle stringByAppendingPathComponent:@"SharedFrameworks/SimulatorKit.framework/SimulatorKit"],
        [developer stringByAppendingPathComponent:@"Library/PrivateFrameworks/SimulatorKit.framework/SimulatorKit"],
    ]) {
        if (dlopen(framework.fileSystemRepresentation, RTLD_NOW | RTLD_GLOBAL)) break;
    }
    return YES;
}

static id findDevice(NSString *developer, NSString *identifier) {
    Class resolver = NSClassFromString(@"SimServiceContext");
    SEL lookup = NSSelectorFromString(@"sharedServiceContextForDeveloperDir:error:");
    if (![resolver respondsToSelector:lookup]) return nil;
    NSError *error = nil;
    id context = ((id (*)(id, SEL, NSString *, NSError **))objc_msgSend)(resolver, lookup, developer, &error);
    id devices = errorCall(context, @"defaultDeviceSetWithError:", &error);
    for (id device in get(devices, @"availableDevices")) {
        NSString *candidate = get(get(device, @"UDID"), @"UUIDString");
        if ([candidate caseInsensitiveCompare:identifier] == NSOrderedSame && candidate.length != 0) return device;
    }
    return nil;
}

static NSArray *displayDescriptors(id device) {
    NSMutableArray *descriptors = [NSMutableArray array];
    for (id port in get(get(device, @"io"), @"deviceIOPorts")) {
        if (![get(port, @"portIdentifier") isEqual:@"com.apple.framebuffer.display"]) continue;
        id descriptor = get(port, @"descriptor");
        if (descriptor) [descriptors addObject:descriptor];
    }
    return descriptors;
}

static IOSurfaceRef surfaceFor(id device) {
    id best = nil;
    size_t area = 0;
    for (id descriptor in displayDescriptors(device)) {
        id candidate = get(descriptor, @"framebufferSurface");
        if (!candidate || CFGetTypeID((__bridge CFTypeRef)candidate) != IOSurfaceGetTypeID()) continue;
        IOSurfaceRef surface = (__bridge IOSurfaceRef)candidate;
        size_t pixels = IOSurfaceGetWidth(surface) * IOSurfaceGetHeight(surface);
        if (pixels > area) {
            area = pixels;
            best = candidate;
        }
    }
    return best ? (__bridge_retained IOSurfaceRef)best : NULL;
}

static BOOL writeSurface(CIContext *context, IOSurfaceRef surface) {
    CIImage *image = [CIImage imageWithIOSurface:surface];
    if (!image) return NO;
    CGImageRef frame = [context createCGImage:image fromRect:image.extent];
    if (!frame) return NO;
    NSMutableData *encoded = [NSMutableData data];
    CGImageDestinationRef destination = CGImageDestinationCreateWithData((__bridge CFMutableDataRef)encoded, CFSTR("public.png"), 1, NULL);
    if (!destination) {
        CGImageRelease(frame);
        return NO;
    }
    CGImageDestinationAddImage(destination, frame, NULL);
    BOOL ready = CGImageDestinationFinalize(destination);
    CFRelease(destination);
    CGImageRelease(frame);
    return ready && fwrite(encoded.bytes, 1, encoded.length, stdout) == encoded.length && fflush(stdout) == 0;
}

static int screenshotStream(NSString *identifier) {
    for (;;) {
        @autoreleasepool {
            NSTask *task = [[NSTask alloc] init];
            task.executableURL = [NSURL fileURLWithPath:@"/usr/bin/xcrun"];
            task.arguments = @[@"simctl", @"io", identifier, @"screenshot", @"--type=png", @"-"];
            task.standardOutput = [NSFileHandle fileHandleWithStandardOutput];
            task.standardError = [NSFileHandle fileHandleWithStandardError];
            NSError *error = nil;
            if (![task launchAndReturnError:&error]) return fail(error.localizedDescription);
            [task waitUntilExit];
            if (task.terminationStatus != 0) return task.terminationStatus;
        }
        usleep(300000);
    }
}

static int frames(id device, NSString *identifier) {
    __block _Atomic uint64_t generation = 0;
    NSUUID *token = NSUUID.UUID;
    dispatch_queue_t callbacks = dispatch_queue_create("es.ai-labs.micro.simulator.frames", DISPATCH_QUEUE_SERIAL);
    SEL subscribe = NSSelectorFromString(@"registerScreenCallbacksWithUUID:callbackQueue:frameCallback:surfacesChangedCallback:propertiesChangedCallback:");
    SEL unsubscribe = NSSelectorFromString(@"unregisterScreenCallbacksWithUUID:");
    NSMutableArray *subscribed = [NSMutableArray array];
    for (id descriptor in displayDescriptors(device)) {
        if (![descriptor respondsToSelector:subscribe]) continue;
        ((void (*)(id, SEL, NSUUID *, dispatch_queue_t, void (^)(void), void (^)(id, id), void (^)(id)))objc_msgSend)(
            descriptor, subscribe, token, callbacks,
            ^{ atomic_fetch_add(&generation, 1); },
            ^(id first, id second) { atomic_fetch_add(&generation, 1); },
            ^(id properties) { atomic_fetch_add(&generation, 1); });
        [subscribed addObject:descriptor];
    }
    void (^releaseCallbacks)(void) = ^{
        for (id descriptor in subscribed) {
            if ([descriptor respondsToSelector:unsubscribe]) {
                ((void (*)(id, SEL, NSUUID *))objc_msgSend)(descriptor, unsubscribe, token);
            }
        }
    };
    CIContext *context = [CIContext contextWithOptions:@{kCIContextCacheIntermediates: @NO}];
    IOSurfaceID recentSurface = 0;
    uint32_t recentSeed = 0;
    uint64_t recentGeneration = 0;
    unsigned misses = 0;
    for (;;) {
        @autoreleasepool {
            IOSurfaceRef surface = surfaceFor(device);
            if (!surface) {
                if (++misses >= 20) {
                    releaseCallbacks();
                    return screenshotStream(identifier);
                }
            } else {
                misses = 0;
                IOSurfaceID current = IOSurfaceGetID(surface);
                uint32_t seed = IOSurfaceGetSeed(surface);
                uint64_t generationNow = atomic_load(&generation);
                if (current != recentSurface || seed != recentSeed || generationNow != recentGeneration) {
                    if (!writeSurface(context, surface)) {
                        CFRelease(surface);
                        releaseCallbacks();
                        return screenshotStream(identifier);
                    }
                    recentSurface = current;
                    recentSeed = seed;
                    recentGeneration = generationNow;
                }
                CFRelease(surface);
            }
        }
        usleep(66667);
    }
}

static xpc_object_t envelope(const char *feature, const char *type, xpc_object_t payload, bool barrier) {
    xpc_object_t message = xpc_dictionary_create(NULL, NULL, 0);
    xpc_dictionary_set_string(message, "featureIdentifier", feature);
    xpc_dictionary_set_string(message, "messageType", type);
    xpc_dictionary_set_bool(message, "isBarrier", barrier);
    xpc_dictionary_set_value(message, "payload", payload);
    return message;
}

static bool waitForHID(xpc_connection_t connection, const char *feature) {
    xpc_object_t payload = xpc_dictionary_create(NULL, NULL, 0);
    xpc_dictionary_set_uint64(payload, "usageCode", 0);
    xpc_dictionary_set_uint64(payload, "state", 2);
    dispatch_semaphore_t received = dispatch_semaphore_create(0);
    __block bool connected = false;
    xpc_connection_send_message_with_reply(
        connection,
        envelope(feature, "IndigoKeyboardButtonEvent", payload, true),
        dispatch_get_global_queue(QOS_CLASS_DEFAULT, 0),
        ^(xpc_object_t reply) {
            connected = xpc_get_type(reply) != XPC_TYPE_ERROR;
            dispatch_semaphore_signal(received);
        });
    return dispatch_semaphore_wait(received, dispatch_time(DISPATCH_TIME_NOW, 4 * NSEC_PER_SEC)) == 0 && connected;
}

static mach_port_t devicePort(id device, const char *service) {
    SEL lookup = NSSelectorFromString(@"lookup:error:");
    if (![device respondsToSelector:lookup]) return MACH_PORT_NULL;
    NSError *error = nil;
    return ((mach_port_t (*)(id, SEL, NSString *, NSError **))objc_msgSend)(
        device, lookup, [NSString stringWithUTF8String:service], &error);
}

static xpc_connection_t deviceConnection(id device, const char *feature, dispatch_queue_t queue, xpc_handler_t handler) {
    SimEndpoint makeEndpoint = (SimEndpoint)dlsym(RTLD_DEFAULT, "xpc_endpoint_create_mach_port_4sim");
    SimDirection enableSimulator = (SimDirection)dlsym(RTLD_DEFAULT, "xpc_connection_enable_sim2host_4sim");
    if (!makeEndpoint || !enableSimulator) return nil;
    mach_port_t port = devicePort(device, feature);
    if (port == MACH_PORT_NULL) return nil;
    xpc_endpoint_t endpoint = makeEndpoint(port, 0, 0);
    if (!endpoint) return nil;
    xpc_connection_t connection = xpc_connection_create_from_endpoint(endpoint);
    if (!connection) return nil;
    enableSimulator(connection);
    xpc_connection_set_target_queue(connection, queue);
    xpc_connection_set_event_handler(connection, handler);
    xpc_connection_resume(connection);
    return connection;
}

static xpc_connection_t connectHID(id device, const char *feature) {
    xpc_connection_t connection = deviceConnection(device, feature,
        dispatch_get_global_queue(QOS_CLASS_DEFAULT, 0), ^(xpc_object_t event) {});
    if (!connection) return nil;
    if (!waitForHID(connection, feature)) {
        xpc_connection_cancel(connection);
        return nil;
    }
    usleep(200000);
    return connection;
}

static const char *motionFeature = "com.apple.coredevice.feature.remote.hid.vendordefined";

static bool canRotate(id device) {
    xpc_connection_t connection = connectHID(device, motionFeature);
    if (connection) {
        xpc_connection_cancel(connection);
        return true;
    }
    mach_port_t port = devicePort(device, "PurpleWorkspacePort");
    if (!MACH_PORT_VALID(port)) return false;
    mach_port_deallocate(mach_task_self(), port);
    return true;
}

static bool motionControl(id device, NSString *control, NSString *kind, id value) {
    typedef CFDataRef (*Serialize)(CFTypeRef, CFOptionFlags);
    Serialize serialize = (Serialize)dlsym(RTLD_DEFAULT, "IOCFSerialize");
    if (!serialize) {
        void *iokit = dlopen("/System/Library/Frameworks/IOKit.framework/IOKit", RTLD_NOW | RTLD_LOCAL);
        if (iokit) serialize = (Serialize)dlsym(iokit, "IOCFSerialize");
    }
    if (!serialize) return false;
    NSDictionary *report = @{
        @"provider": @"com.apple.Virtualization.VirtualMachines",
        @"source": control, @"type": kind, @"value": value,
    };
    NSData *encoded = CFBridgingRelease(serialize((__bridge CFDictionaryRef)report, 1));
    if (!encoded) return false;
    xpc_connection_t connection = connectHID(device, motionFeature);
    if (!connection) return false;
    xpc_object_t event = xpc_dictionary_create(NULL, NULL, 0);
    xpc_dictionary_set_uint64(event, "usagePage", 0xff61);
    xpc_dictionary_set_uint64(event, "usage", 0x5b);
    xpc_dictionary_set_uint64(event, "version", 0);
    xpc_dictionary_set_data(event, "data", encoded.bytes, encoded.length);
    xpc_connection_send_message(connection, envelope(motionFeature, "IndigoVendorDefinedEvent", event, false));
    bool delivered = waitForHID(connection, motionFeature);
    usleep(100000);
    xpc_connection_cancel(connection);
    return delivered;
}

static int rotate(id device, NSString *mode) {
    bool landscape = [mode isEqualToString:@"landscape-left"];
    if (!landscape && ![mode isEqualToString:@"portrait"]) return fail(@"Invalid Simulator orientation.");
    if (motionControl(device, @"orientation-picker-control", @"enum", mode)) return 0;
    mach_port_t port = devicePort(device, "PurpleWorkspacePort");
    if (!MACH_PORT_VALID(port)) return fail(@"This Simulator runtime has no rotation service.");
    struct {
        mach_msg_header_t header;
        uint32_t type;
        uint8_t reserved[44];
        uint32_t dataLength;
        uint32_t orientation;
        uint8_t trailing[28];
    } event = {0};
    _Static_assert(sizeof(event) == 108, "Simulator orientation event layout");
    event.header.msgh_bits = MACH_MSGH_BITS(MACH_MSG_TYPE_COPY_SEND, 0);
    event.header.msgh_size = sizeof(event);
    event.header.msgh_remote_port = port;
    event.header.msgh_id = 0x7b;
    event.type = 0x20000 | 50;
    event.dataLength = sizeof(event.orientation);
    event.orientation = landscape ? 3 : 1;
    mach_msg_return_t result = mach_msg(&event.header, MACH_SEND_MSG | MACH_SEND_TIMEOUT,
        sizeof(event), 0, MACH_PORT_NULL, 500, MACH_PORT_NULL);
    mach_port_deallocate(mach_task_self(), port);
    return result == MACH_MSG_SUCCESS ? 0 : fail(@"The Simulator did not accept the rotation event.");
}

static void touch(xpc_connection_t connection, uint64_t phase, double x, double y) {
    xpc_object_t coordinate = xpc_dictionary_create(NULL, NULL, 0);
    xpc_dictionary_set_double(coordinate, "x", x);
    xpc_dictionary_set_double(coordinate, "y", y);
    xpc_object_t event = xpc_dictionary_create(NULL, NULL, 0);
    xpc_dictionary_set_value(event, "pointOne", coordinate);
    xpc_dictionary_set_uint64(event, "eventType", phase);
    xpc_dictionary_set_uint64(event, "edge", 0);
    xpc_dictionary_set_uint64(event, "target", 0);
    xpc_connection_send_message(connection, envelope(digitizer, "IndigoDigitizerEvent", event, false));
}

static int touchStream(id device) {
    IOSurfaceRef surface = surfaceFor(device);
    if (!surface) return fail(@"The simulator input needs an available display framebuffer.");
    double width = IOSurfaceGetWidth(surface), height = IOSurfaceGetHeight(surface);
    CFRelease(surface);
    xpc_connection_t connection = connectHID(device, digitizer);
    if (!connection) return fail(@"The native Simulator digitizer is unavailable.");
    bool pressed = false;
    double lastX = 0, lastY = 0;
    char line[128];
    while (fgets(line, sizeof(line), stdin)) {
        unsigned phase;
        double x, y;
        if (sscanf(line, "%u %lf %lf", &phase, &x, &y) != 3 || phase > 2 ||
            !isfinite(x) || !isfinite(y) || x < 0 || y < 0 || x > width || y > height) continue;
        if (phase == 0 && pressed) touch(connection, 2, lastX, lastY);
        if (phase != 0 && !pressed) continue;
        lastX = x / width; lastY = y / height;
        touch(connection, phase, lastX, lastY);
        pressed = phase != 2;
    }
    if (pressed) touch(connection, 2, lastX, lastY);
    bool delivered = waitForHID(connection, digitizer);
    xpc_connection_cancel(connection);
    return delivered ? 0 : fail(@"The Simulator did not acknowledge the input.");
}

static void key(xpc_connection_t connection, uint64_t code, uint64_t state, bool hardware) {
    xpc_object_t payload = xpc_dictionary_create(NULL, NULL, 0);
    xpc_dictionary_set_uint64(payload, "usageCode", code);
    xpc_dictionary_set_uint64(payload, "state", state);
    if (hardware) xpc_dictionary_set_uint64(payload, "usagePage", 0x0C);
    xpc_connection_send_message(
        connection, envelope(digitizer, hardware ? "IndigoButtonEvent" : "IndigoKeyboardButtonEvent", payload, false));
}

static int keyboardUsage(unsigned char ch, BOOL *shift) {
    *shift = NO;
    if (ch >= 'a' && ch <= 'z') return 4 + ch - 'a';
    if (ch >= 'A' && ch <= 'Z') { *shift = YES; return 4 + ch - 'A'; }
    if (ch >= '1' && ch <= '9') return 30 + ch - '1';
    if (ch == '0') return 39;
    if (ch == ' ') return 44;
    if (ch == '\n' || ch == '\r') return 40;
    const char *plain = "-=[]\\;'\x60,./";
    const char *shifted = "_+{}|:\"~<>?";
    int usages[] = {45, 46, 47, 48, 49, 51, 52, 53, 54, 55, 56};
    const char *found = strchr(plain, ch);
    if (found) return usages[found - plain];
    found = strchr(shifted, ch);
    if (found) { *shift = YES; return usages[found - shifted]; }
    const char *numbers = "!@#$%^&*()";
    found = strchr(numbers, ch);
    if (found) { *shift = YES; return 30 + (int)(found - numbers); }
    return -1;
}

static int input(id device, NSString *action, NSArray<NSString *> *arguments) {
    if ([action isEqual:@"tap"] || [action isEqual:@"swipe"]) {
        NSUInteger count = [action isEqual:@"tap"] ? 2 : 4;
        if (arguments.count != count) return fail(@"Provide complete tap or swipe coordinates.");
        IOSurfaceRef surface = surfaceFor(device);
        if (!surface) return fail(@"The simulator input needs an available display framebuffer.");
        double width = IOSurfaceGetWidth(surface);
        double height = IOSurfaceGetHeight(surface);
        CFRelease(surface);
        double x = arguments[0].doubleValue / width;
        double y = arguments[1].doubleValue / height;
        double endX = count == 4 ? arguments[2].doubleValue / width : x;
        double endY = count == 4 ? arguments[3].doubleValue / height : y;
        for (NSNumber *position in @[@(x), @(y), @(endX), @(endY)]) {
            if (!(position.doubleValue >= 0. && position.doubleValue <= 1.)) {
                return fail(@"The input coordinates are outside the simulator display.");
            }
        }
        xpc_connection_t connection = connectHID(device, digitizer);
        if (!connection) return fail(@"The native Simulator digitizer is unavailable.");
        touch(connection, 0, x, y);
        if (count == 4) {
            for (int step = 1; step < 15; step++) {
                usleep(18000);
                double portion = step / 15.;
                touch(connection, 1, x + (endX - x) * portion, y + (endY - y) * portion);
            }
        } else {
            usleep(35000);
        }
        touch(connection, 2, endX, endY);
        bool delivered = waitForHID(connection, digitizer);
        usleep(80000);
        xpc_connection_cancel(connection);
        return delivered ? 0 : fail(@"The Simulator did not acknowledge the input.");
    }
    if ([action isEqual:@"paste"]) {
        xpc_connection_t connection = connectHID(device, digitizer);
        if (!connection) return fail(@"The native Simulator digitizer is unavailable.");
        key(connection, 227, 1, false);
        key(connection, 25, 1, false);
        usleep(35000);
        key(connection, 25, 2, false);
        key(connection, 227, 2, false);
        bool delivered = waitForHID(connection, digitizer);
        usleep(200000);
        xpc_connection_cancel(connection);
        return delivered ? 0 : fail(@"The Simulator did not acknowledge the paste shortcut.");
    }
    if (arguments.count != 1) return fail(@"Provide a key, text, or button name.");
    NSString *argument = arguments.firstObject;
    if (![action isEqual:@"text"] && ![action isEqual:@"key"] && ![action isEqual:@"button"]) {
        return fail(@"Unsupported native Simulator input action.");
    }
    uint64_t usage = 0;
    if ([action isEqual:@"text"]) {
        if ([argument lengthOfBytesUsingEncoding:NSUTF8StringEncoding] > 2048) {
            return fail(@"Send at most 2,048 characters of Simulator text per action.");
        }
        for (const unsigned char *ch = (const unsigned char *)argument.UTF8String; *ch; ch++) {
            BOOL shift;
            if (keyboardUsage(*ch, &shift) < 0) return fail(@"Native Simulator typing currently supports the US ASCII keyboard.");
        }
    } else if ([action isEqual:@"button"]) {
        argument = argument.lowercaseString;
        if ([argument isEqual:@"home"]) usage = 0x40;
        else if ([argument isEqual:@"lock"] || [argument isEqual:@"side"]) usage = 0x30;
        else return fail(@"Unsupported native Simulator button.");
    } else {
        NSScanner *number = [NSScanner scannerWithString:argument];
        unsigned long long parsed = 0;
        if (![number scanUnsignedLongLong:&parsed] || !number.isAtEnd || parsed == 0 || parsed > 255) {
            return fail(@"The Simulator key code is invalid.");
        }
        usage = parsed;
    }
    xpc_connection_t connection = connectHID(device, digitizer);
    if (!connection) return fail(@"The native Simulator digitizer is unavailable.");
    if ([action isEqual:@"text"]) {
        for (const unsigned char *ch = (const unsigned char *)argument.UTF8String; *ch; ch++) {
            BOOL shift;
            int code = keyboardUsage(*ch, &shift);
            if (shift) key(connection, 225, 1, false);
            key(connection, (uint64_t)code, 1, false);
            key(connection, (uint64_t)code, 2, false);
            if (shift) key(connection, 225, 2, false);
            usleep(10000);
        }
    } else {
        bool hardware = [action isEqual:@"button"];
        key(connection, usage, 1, hardware);
        usleep(35000);
        key(connection, usage, 2, hardware);
    }
    bool delivered = waitForHID(connection, digitizer);
    usleep(80000);
    xpc_connection_cancel(connection);
    return delivered ? 0 : fail(@"The Simulator did not acknowledge the input.");
}

#import "ios_native_ax.h"
#import "ios_native_hinge.h"

int main(int argc, const char *argv[]) {
    @autoreleasepool {
        if (argc < 3) return fail(@"Usage: simulator-native developer-directory action [device] [arguments]");
        NSString *developer = [NSString stringWithUTF8String:argv[1]];
        NSString *action = [NSString stringWithUTF8String:argv[2]];
        setenv("DEVELOPER_DIR", developer.fileSystemRepresentation, 1);
        BOOL core = loadSimulator(developer);
        if ([action isEqual:@"probe"]) {
            BOOL dtuhid = dlsym(RTLD_DEFAULT, "xpc_endpoint_create_mach_port_4sim") != NULL &&
                dlsym(RTLD_DEFAULT, "xpc_connection_enable_sim2host_4sim") != NULL;
            BOOL ax = loadAXTranslator() &&
                [NSClassFromString(@"SimDevice") instancesRespondToSelector:NSSelectorFromString(@"sendAccessibilityRequestAsync:completionQueue:completionHandler:")];
            printf("{\"coreSimulator\":%s,\"dtuhid\":%s,\"accessibilityTranslation\":%s}\n",
                core ? "true" : "false", dtuhid ? "true" : "false", ax ? "true" : "false");
            return core ? 0 : 1;
        }
        if (argc < 4) return fail(@"The Simulator identifier is required.");
        NSString *identifier = [NSString stringWithUTF8String:argv[3]];
        id device = core ? findDevice(developer, identifier) : nil;
        if ([action isEqual:@"stream"]) {
            return device ? frames(device, identifier) : screenshotStream(identifier);
        }
        if (!device) return fail(@"The simulator is unavailable to the native Xcode helper.");
        if ([action isEqual:@"touch-stream"]) return touchStream(device);
        if ([action isEqual:@"can-read-ax"] || [action isEqual:@"read-ax"]) {
            BOOL probe = [action isEqual:@"can-read-ax"];
            dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
                @autoreleasepool { exit(readNativeAX(device, probe)); }
            });
            dispatch_main();
        }
        if ([action isEqual:@"hinge"]) return readHinge(device, identifier);
        if ([action isEqual:@"set-hinge"] && argc == 5) return writeHinge(device, [NSString stringWithUTF8String:argv[4]]);
        if ([action isEqual:@"can-rotate"]) return canRotate(device) ? 0 : 1;
        if ([action isEqual:@"rotate"] && argc == 5) return rotate(device, [NSString stringWithUTF8String:argv[4]]);
        NSMutableArray<NSString *> *arguments = [NSMutableArray array];
        for (int index = 4; index < argc; index++) [arguments addObject:[NSString stringWithUTF8String:argv[index]]];
        return input(device, action, arguments);
    }
}
