#import <AppKit/AppKit.h>

@interface MicroSimulatorAXBridge : NSObject
@property(nonatomic, strong) id device;
@property(nonatomic, strong) dispatch_queue_t callbacks;
@property(nonatomic) CFAbsoluteTime deadline;
@property(nonatomic) BOOL timedOut;
@end

@implementation MicroSimulatorAXBridge
- (id (^)(id))accessibilityTranslationDelegateBridgeCallbackWithToken:(NSString *)token {
    return ^id(id request) {
        Class responseClass = NSClassFromString(@"AXPTranslatorResponse");
        CFAbsoluteTime remaining = self.deadline - CFAbsoluteTimeGetCurrent();
        if (self.timedOut || remaining <= 0.) return get(responseClass, @"empty");
        SEL selector = NSSelectorFromString(@"sendAccessibilityRequestAsync:completionQueue:completionHandler:");
        dispatch_semaphore_t done = dispatch_semaphore_create(0);
        __block id answer;
        ((void (*)(id, SEL, id, dispatch_queue_t, void (^)(id)))objc_msgSend)(
            self.device, selector, request, self.callbacks, ^(id response) {
                answer = response;
                dispatch_semaphore_signal(done);
            });
        if (dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW,
            (int64_t)(MIN(remaining, 0.75) * NSEC_PER_SEC))) != 0) {
            self.timedOut = YES;
            return get(responseClass, @"empty");
        }
        return answer ?: get(responseClass, @"empty");
    };
}

- (CGRect)accessibilityTranslationConvertPlatformFrameToSystem:(CGRect)frame withToken:(NSString *)token {
    return frame;
}

- (id)accessibilityTranslationRootParentWithToken:(NSString *)token {
    return nil;
}
@end

static Class loadAXTranslator(void) {
    const char *framework = "/System/Library/PrivateFrameworks/AccessibilityPlatformTranslation.framework/AccessibilityPlatformTranslation";
    return dlopen(framework, RTLD_NOW | RTLD_GLOBAL) ? NSClassFromString(@"AXPTranslator") : Nil;
}

static id nativeAXTranslator(id device) {
    if (![device respondsToSelector:NSSelectorFromString(@"sendAccessibilityRequestAsync:completionQueue:completionHandler:")]) {
        return nil;
    }
    Class translation = loadAXTranslator();
    id translator = get(translation, @"sharedmacOSInstance") ?: get(translation, @"sharedInstance");
    if (![translator respondsToSelector:NSSelectorFromString(@"frontmostApplicationWithDisplayId:bridgeDelegateToken:")] ||
        ![translator respondsToSelector:NSSelectorFromString(@"macPlatformElementFromTranslation:")] ||
        ![translator respondsToSelector:NSSelectorFromString(@"setBridgeTokenDelegate:")] ||
        ![translator respondsToSelector:NSSelectorFromString(@"setSupportsDelegateTokens:")]) {
        return nil;
    }
    return translator;
}

static NSDictionary *nativeAXNode(NSAccessibilityElement *element, MicroSimulatorAXBridge *bridge,
                                  NSHashTable *ancestors, unsigned depth, unsigned *budget) {
    if (!element || bridge.timedOut || depth >= 32 || *budget == 0 || [ancestors containsObject:element]) return nil;
    (*budget)--;
    [ancestors addObject:element];
    NSMutableDictionary *node = [NSMutableDictionary dictionary];
    CGRect frame = element.accessibilityFrame;
    if (!CGRectIsNull(frame) && !CGRectIsInfinite(frame) && isfinite(frame.origin.x) && isfinite(frame.origin.y) &&
        isfinite(frame.size.width) && isfinite(frame.size.height)) {
        node[@"frame"] = @{@"x": @(frame.origin.x), @"y": @(frame.origin.y),
                           @"width": @(frame.size.width), @"height": @(frame.size.height)};
    }
    for (NSString *attribute in @[@"label", @"role", @"title", @"identifier", @"value"]) {
        NSString *selector = [@"accessibility" stringByAppendingString:attribute.capitalizedString];
        id value = get(element, selector);
        if ([value isKindOfClass:NSString.class] || [value isKindOfClass:NSNumber.class]) { node[attribute] = value; }
    }
    NSMutableArray *children = [NSMutableArray array];
    id elements = get(element, @"accessibilityChildren");
    if ([elements isKindOfClass:NSArray.class]) {
        for (NSAccessibilityElement *child in elements) {
            NSDictionary *descendant = nativeAXNode(child, bridge, ancestors, depth + 1, budget);
            if (descendant) [children addObject:descendant];
            if (bridge.timedOut || *budget == 0) break;
        }
    }
    node[@"children"] = children;
    [ancestors removeObject:element];
    return node;
}

static int readNativeAX(id device, BOOL probe) {
    id translator = nativeAXTranslator(device);
    if (!translator) return fail(@"Xcode does not expose structured accessibility for this Simulator.");
    MicroSimulatorAXBridge *bridge = [MicroSimulatorAXBridge new];
    bridge.device = device;
    bridge.callbacks = dispatch_queue_create("micro.simulator.ax.reply", DISPATCH_QUEUE_SERIAL);
    bridge.deadline = CFAbsoluteTimeGetCurrent() + (probe ? 1.0 : 4.0);
    NSString *token = NSUUID.UUID.UUIDString;
    ((void (*)(id, SEL, BOOL))objc_msgSend)(translator, NSSelectorFromString(@"setSupportsDelegateTokens:"), YES);
    ((void (*)(id, SEL, id))objc_msgSend)(translator, NSSelectorFromString(@"setBridgeTokenDelegate:"), bridge);
    id root = ((id (*)(id, SEL, unsigned int, id))objc_msgSend)(
        translator, NSSelectorFromString(@"frontmostApplicationWithDisplayId:bridgeDelegateToken:"), 0, token);
    if (!root || bridge.timedOut) return fail(@"The Simulator accessibility service did not return a foreground application.");
    if (probe) return 0;
    id element = ((id (*)(id, SEL, id))objc_msgSend)(
        translator, NSSelectorFromString(@"macPlatformElementFromTranslation:"), root);
    unsigned budget = 300;
    NSDictionary *node = nativeAXNode(element, bridge,
        [NSHashTable hashTableWithOptions:NSPointerFunctionsObjectPointerPersonality], 0, &budget);
    if (bridge.timedOut || !node) return fail(@"The Simulator accessibility service did not return a tree.");
    NSData *encoded = [NSJSONSerialization dataWithJSONObject:@[node] options:0 error:nil];
    if (!encoded || fwrite(encoded.bytes, 1, encoded.length, stdout) != encoded.length) {
        return fail(@"The Simulator accessibility tree could not be encoded.");
    }
    return 0;
}
