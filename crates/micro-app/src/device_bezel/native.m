#import <AppKit/AppKit.h>
#import <SceneKit/SceneKit.h>
#import "body.h"
#import <Metal/Metal.h>
#import <math.h>
#import <stdint.h>

// The callback runs on the main thread while the native view is alive.
typedef void (*DeviceInput)(void *, uint64_t, int, double, double, double, double, const char *);

@interface MicroDeviceScene : SCNView
@property(nonatomic, assign) void *bridgeContext;
@property(nonatomic, assign) uint64_t generation;
@property(nonatomic, assign) uint64_t gestureGeneration;
@property(nonatomic, assign) DeviceInput input;
@property(nonatomic, strong) SCNNode *deviceNode;
@property(nonatomic, strong) SCNNode *screenNode;
@property(nonatomic, strong) SCNNode *cameraNode;
@property(nonatomic, strong) SCNNode *keyboardNode;
@property(nonatomic, strong) SCNNode *wingNode;
@property(nonatomic, strong) SCNNode *rightWingNode;
@property(nonatomic, strong) SCNNode *coverNode;
@property(nonatomic, strong) SCNNode *innerLeftNode;
@property(nonatomic, strong) SCNNode *innerRightNode;
@property(nonatomic, assign) BOOL innerDisplay;
@property(nonatomic, assign) BOOL landscape;
@property(nonatomic, assign) NSInteger profile;
@property(nonatomic, assign) NSPoint downPoint;
@property(nonatomic, assign) CGPoint screenStart;
@property(nonatomic, assign) CGPoint screenLast;
@property(nonatomic, assign) CGPoint screenDx;
@property(nonatomic, assign) CGPoint screenDy;
@property(nonatomic, assign) BOOL screenGesture;
@property(nonatomic, assign) BOOL moved;
@property(nonatomic, assign) CGFloat yaw;
@property(nonatomic, assign) CGFloat pitch;
@property(nonatomic, assign) CGFloat deviceWidth;
@property(nonatomic, assign) CGFloat deviceHeight;
@property(nonatomic, strong) NSMutableDictionary<NSString *, SCNNode *> *modelCache;
@property(nonatomic, strong) id focusMonitor;
@end

@implementation MicroDeviceScene
- (BOOL)acceptsFirstResponder { return YES; }
- (void)sendScreenPoint:(CGPoint)point phase:(int)phase {
    if (!self.input) return;
    if (self.landscape) point = CGPointMake(1.0-point.y, point.x);
    if (self.innerDisplay) point = CGPointMake(point.y, 1.0-point.x);
    self.input(self.bridgeContext, self.gestureGeneration, phase, point.x, point.y, 0, 0, NULL);
}
- (void)cancelScreenGesture {
    if (self.screenGesture) {
        [self sendScreenPoint:self.screenLast phase:4];
        self.screenGesture = NO;
    }
}
- (void)returnFocusToHost {
    [self cancelScreenGesture];
    if (self.window.firstResponder == self && self.superview) {
        [self.window makeFirstResponder:self.superview];
    }
}
- (void)viewWillMoveToSuperview:(NSView *)superview {
    if (superview != self.superview) [self returnFocusToHost];
    [super viewWillMoveToSuperview:superview];
}
- (void)setHidden:(BOOL)hidden {
    if (hidden) [self returnFocusToHost];
    [super setHidden:hidden];
}
- (void)viewDidMoveToWindow {
    [super viewDidMoveToWindow];
    if (self.focusMonitor) {
        [NSEvent removeMonitor:self.focusMonitor];
        self.focusMonitor = nil;
    }
    if (!self.window) return;
    __weak MicroDeviceScene *weakView = self;
    self.focusMonitor = [NSEvent addLocalMonitorForEventsMatchingMask:NSEventMaskLeftMouseDown handler:^NSEvent *(NSEvent *event) {
        MicroDeviceScene *view = weakView;
        if (!view || event.window != view.window || view.window.firstResponder != view) return event;
        NSPoint point = [view convertPoint:event.locationInWindow fromView:nil];
        if (!NSPointInRect(point, view.bounds) && view.superview) {
            [view returnFocusToHost];
        }
        return event;
    }];
}
- (void)layout {
    [super layout];
    if (!self.cameraNode || self.bounds.size.width <= 0 || self.bounds.size.height <= 0) return;
    CGFloat aspect = self.bounds.size.width / self.bounds.size.height;
    CGFloat scale = 2 * tan(32.0 * M_PI / 360.0);
    CGFloat distance = fmax(self.deviceHeight / scale, self.deviceWidth / (scale * aspect)) * 1.12;
    self.cameraNode.position = SCNVector3Make(0, 0, distance);
}
- (nullable SCNHitTestResult *)screenAt:(NSPoint)point {
    for (SCNHitTestResult *hit in [self hitTest:point options:@{SCNHitTestFirstFoundOnlyKey: @NO}]) {
        for (SCNNode *node = hit.node; node; node = node.parentNode) {
            if (node == self.screenNode || node == self.coverNode || node == self.innerLeftNode || node == self.innerRightNode) return hit;
        }
    }
    return nil;
}
- (void)mouseDown:(NSEvent *)event {
    [self.window makeFirstResponder:self];
    self.downPoint = [self convertPoint:event.locationInWindow fromView:nil];
    SCNHitTestResult *hit = [self screenAt:self.downPoint];
    self.screenGesture = hit != nil;
    self.gestureGeneration = self.generation;
    self.moved = NO;
    if (hit) {
        self.screenStart = self.screenLast = [hit textureCoordinatesWithMappingChannel:0];
        SCNHitTestResult *right = [self screenAt:NSMakePoint(self.downPoint.x + 3, self.downPoint.y)];
        SCNHitTestResult *above = [self screenAt:NSMakePoint(self.downPoint.x, self.downPoint.y + 3)];
        CGPoint x = right ? [right textureCoordinatesWithMappingChannel:0] : self.screenStart;
        CGPoint y = above ? [above textureCoordinatesWithMappingChannel:0] : self.screenStart;
        self.screenDx = CGPointMake((x.x-self.screenStart.x)/3, (x.y-self.screenStart.y)/3);
        self.screenDy = CGPointMake((y.x-self.screenStart.x)/3, (y.y-self.screenStart.y)/3);
        [self sendScreenPoint:self.screenStart phase:0];
    }
}
- (void)mouseDragged:(NSEvent *)event {
    NSPoint point = [self convertPoint:event.locationInWindow fromView:nil];
    CGFloat dx = point.x - self.downPoint.x, dy = point.y - self.downPoint.y;
    if (fabs(dx) + fabs(dy) > 3) self.moved = YES;
    if (self.screenGesture) {
        SCNHitTestResult *hit = [self screenAt:point];
        if (hit) {
            self.screenLast = [hit textureCoordinatesWithMappingChannel:0];
        } else {
            CGFloat dx = point.x-self.downPoint.x, dy = point.y-self.downPoint.y;
            self.screenLast = CGPointMake(fmax(0,fmin(1,self.screenStart.x+dx*self.screenDx.x+dy*self.screenDy.x)),
                                          fmax(0,fmin(1,self.screenStart.y+dx*self.screenDx.y+dy*self.screenDy.y)));
        }
        [self sendScreenPoint:self.screenLast phase:3];
    } else {
        self.yaw += dx * 0.008;
        self.pitch = fmax(-1.25, fmin(1.25, self.pitch - dy * 0.008));
        self.deviceNode.eulerAngles = SCNVector3Make(self.pitch, self.yaw, self.landscape ? -M_PI_2 : 0);
        self.downPoint = point;
    }
}
- (void)mouseUp:(NSEvent *)event {
    if (!self.screenGesture || !self.input) return;
    NSPoint point = [self convertPoint:event.locationInWindow fromView:nil];
    SCNHitTestResult *hit = [self screenAt:point];
    CGPoint end = hit ? [hit textureCoordinatesWithMappingChannel:0] : self.screenLast;
    [self sendScreenPoint:end phase:4];
    self.screenGesture = NO;
}
- (void)keyDown:(NSEvent *)event {
    if (!self.input) { [super keyDown:event]; return; }
    if (event.modifierFlags & NSEventModifierFlagCommand) {
        if ([event.charactersIgnoringModifiers.lowercaseString isEqualToString:@"v"]) {
            NSString *text = [NSPasteboard.generalPasteboard stringForType:NSPasteboardTypeString];
            if (text.length) self.input(self.bridgeContext, self.generation, 2, 0, 0, 0, 0, text.UTF8String);
            return;
        }
        [super keyDown:event];
        return;
    }
    NSString *key = nil;
    switch (event.keyCode) {
        case 36: key = @"enter"; break;
        case 48: key = @"tab"; break;
        case 51: key = @"backspace"; break;
        case 53: key = @"escape"; break;
        case 123: key = @"left"; break;
        case 124: key = @"right"; break;
        case 125: key = @"down"; break;
        case 126: key = @"up"; break;
        default: break;
    }
    NSString *text = event.characters ?: @"";
    NSString *payload = key ?: text;
    if (payload.length) self.input(self.bridgeContext, self.generation, key ? 1 : 2, 0, 0, 0, 0, payload.UTF8String);
}
@end

static NSURL *modelURL(NSString *identifier) {
    NSString *directory = NSProcessInfo.processInfo.environment[@"MICRO_DEVICE_MODELS_DIR"];
    if (directory.length) {
        NSURL *url = [NSURL fileURLWithPath:[directory stringByAppendingPathComponent:[identifier stringByAppendingPathExtension:@"usdz"]]];
        if ([NSFileManager.defaultManager fileExistsAtPath:url.path]) return url;
    }
    return [NSBundle.mainBundle URLForResource:identifier withExtension:@"usdz" subdirectory:@"DeviceModels"];
}

static SCNNode *modelNode(MicroDeviceScene *view, NSString *identifier) {
    SCNNode *cached = view.modelCache[identifier];
    if (cached) return [cached clone];
    NSURL *url = modelURL(identifier);
    if (!url) return nil;
    SCNScene *scene = [SCNScene sceneWithURL:url options:nil error:nil];
    if (!scene) return nil;
    view.modelCache[identifier] = scene.rootNode;
    return [scene.rootNode clone];
}

static void setScreenImage(SCNNode *node, NSImage *image, BOOL landscape) {
    if (node.geometry) {
        for (SCNMaterial *material in node.geometry.materials) {
            material.diffuse.contents = image;
            material.lightingModelName = SCNLightingModelConstant;
            SCNMatrix4 transform = SCNMatrix4Identity;
            if (landscape) {
                transform.m11 = 0; transform.m12 = 1;
                transform.m21 = -1; transform.m22 = 0;
                transform.m41 = 1;
            }
            material.diffuse.contentsTransform = transform;
        }
    }
    for (SCNNode *child in node.childNodes) setScreenImage(child, image, landscape);
}

static void studioLight(SCNNode *parent, SCNLightType type, unsigned color,
                        CGFloat intensity, SCNVector3 position) {
    SCNNode *lamp = [SCNNode node];
    lamp.light = [SCNLight light];
    lamp.light.type = type;
    lamp.light.color = [NSColor colorWithSRGBRed:((color >> 16) & 255) / 255.
                                           green:((color >> 8) & 255) / 255.
                                            blue:(color & 255) / 255. alpha:1];
    lamp.light.intensity = intensity;
    lamp.position = position;
    [parent addChildNode:lamp];
    if ([type isEqualToString:SCNLightTypeDirectional]) [lamp lookAt:SCNVector3Zero];
}

static void configure(MicroDeviceScene *view, double aspect, NSInteger profile) {
    if (!isfinite(aspect) || aspect < 0.25 || aspect > 2.5) aspect = 0.5;
    SCNScene *scene = [SCNScene scene];
    SCNNode *root = [SCNNode node];
    [scene.rootNode addChildNode:root];
    CGSize screenSize;
    SCNNode *display = MicroDeviceBody(root, aspect, profile, &screenSize);
    CGFloat width = screenSize.width, height = screenSize.height;
    view.profile = profile;
    view.wingNode = nil;
    view.rightWingNode = nil;
    view.coverNode = nil;
    view.innerLeftNode = nil;
    view.innerRightNode = nil;
    view.innerDisplay = NO;
    view.landscape = NO;
    view.keyboardNode = nil;
    if (profile == 2) {
        SCNBox *base = [SCNBox boxWithWidth:width+0.07 height:0.04 length:height*0.68 chamferRadius:0.03];
        base.firstMaterial.diffuse.contents = [NSColor colorWithCalibratedWhite:0.17 alpha:1];
        SCNNode *keyboard = [SCNNode nodeWithGeometry:base];
        keyboard.position = SCNVector3Make(0, -height/2-0.09, height*0.30);
        keyboard.hidden = YES;
        [root addChildNode:keyboard];
        view.keyboardNode = keyboard;
    } else if (profile == 3) {
        SCNBox *wing = [SCNBox boxWithWidth:width height:height+0.07 length:0.11 chamferRadius:0.07];
        wing.firstMaterial.diffuse.contents = [NSColor colorWithCalibratedWhite:0.16 alpha:1];
        SCNNode *pivot = [SCNNode node];
        pivot.position = SCNVector3Make(-width/2-0.035, 0, 0);
        SCNNode *wingBody = [SCNNode nodeWithGeometry:wing];
        wingBody.position = SCNVector3Make(-width/2, 0, 0);
        [pivot addChildNode:wingBody];
        [root addChildNode:pivot];
        view.wingNode = pivot;
    }
    NSString *identifier = profile == 1 ? @"iphone-18-pro" : profile == 4 ? @"iphone-18-pro-max" : profile == 2 ? @"ipad-pro-13-m5" : profile == 3 ? @"iphone-duo" : nil;
    SCNNode *model = identifier ? modelNode(view, identifier) : nil;
    SCNNode *modelScreen = [model childNodeWithName:@"device_screen" recursively:YES];
    SCNNode *cover = [model childNodeWithName:@"cover_display" recursively:YES];
    SCNNode *innerLeft = [model childNodeWithName:@"inner_display_left" recursively:YES];
    SCNNode *innerRight = [model childNodeWithName:@"inner_display_right" recursively:YES];
    SCNNode *leftHalf = [model childNodeWithName:@"left_half" recursively:YES];
    SCNNode *rightHalf = [model childNodeWithName:@"right_half" recursively:YES];
    if (modelScreen || (cover && innerLeft && innerRight && leftHalf && rightHalf)) {
        [root.childNodes makeObjectsPerformSelector:@selector(removeFromParentNode)];
        [root addChildNode:model];
        display = modelScreen ?: cover;
        if (profile == 3) {
            view.wingNode = leftHalf;
            view.rightWingNode = rightHalf;
            view.coverNode = cover;
            view.innerLeftNode = innerLeft;
            view.innerRightNode = innerRight;
            view.innerDisplay = aspect > 1;
            cover.hidden = view.innerDisplay;
            innerLeft.hidden = !view.innerDisplay;
            innerRight.hidden = !view.innerDisplay;
        }
        if (profile == 2) {
            SCNNode *keyboard = modelNode(view, @"ipad-pro-13-m5-magic-keyboard");
            keyboard = keyboard ?: view.keyboardNode;
            keyboard.hidden = YES;
            if (keyboard) [root addChildNode:keyboard];
            view.keyboardNode = keyboard;
        }
        SCNVector3 minimum, maximum;
        if ([model getBoundingBoxMin:&minimum max:&maximum]) {
            height = maximum.y - minimum.y;
            width = maximum.x - minimum.x;
            if (profile == 3) width /= 2;
        }
        if (profile != 3 && aspect > 1) {
            view.landscape = YES;
            root.eulerAngles = SCNVector3Make(0, 0, -M_PI_2);
            CGFloat previousWidth = width; width = height; height = previousWidth;
        }
    }
    SCNNode *camera = [SCNNode node];
    camera.camera = [SCNCamera camera];
    camera.camera.fieldOfView = 32;
    [scene.rootNode addChildNode:camera];
    studioLight(scene.rootNode, SCNLightTypeAmbient, 0xffffff, 240, SCNVector3Zero);
    studioLight(scene.rootNode, SCNLightTypeDirectional, 0xe4edff, 500, SCNVector3Make(-3, 4, 5));
    studioLight(scene.rootNode, SCNLightTypeDirectional, 0xffffff, 400, SCNVector3Make(3, 1, -3));
    studioLight(scene.rootNode, SCNLightTypeDirectional, 0x9facd4, 200, SCNVector3Make(-2, -2, -4));
    view.deviceNode = root;
    view.screenNode = display;
    view.cameraNode = camera;
    view.deviceWidth = (width + 0.07) * (profile == 3 ? 2 : 1);
    view.deviceHeight = height + 0.2;
    view.scene = scene;
    view.pointOfView = camera;
    view.yaw = 0; view.pitch = 0;
    [view setNeedsLayout:YES];
}

void *micro_device_view_create(void *context, DeviceInput input) {
    MicroDeviceScene *view = [[MicroDeviceScene alloc] initWithFrame:NSMakeRect(0, 0, 1, 1) options:@{SCNPreferredRenderingAPIKey: @(SCNRenderingAPIMetal)}];
    view.modelCache = [NSMutableDictionary dictionary];
    view.bridgeContext = context; view.input = input;
    view.backgroundColor = NSColor.clearColor;
    view.antialiasingMode = SCNAntialiasingModeMultisampling4X;
    configure(view, 0.5, 0);
    return (__bridge_retained void *)view;
}
void micro_device_view_configure(void *opaque, double aspect, uint64_t generation, int profile) {
    MicroDeviceScene *view = (__bridge MicroDeviceScene *)opaque;
    if (view.generation != generation) [view.modelCache removeAllObjects];
    view.generation = generation;
    configure(view, aspect, profile);
}
void micro_device_view_frame(void *opaque, const unsigned char *bytes, size_t length) {
    MicroDeviceScene *view = (__bridge MicroDeviceScene *)opaque;
    NSData *data = [NSData dataWithBytes:bytes length:length];
    NSImage *image = [[NSImage alloc] initWithData:data];
    if (image) {
        setScreenImage(view.screenNode, image, view.landscape);
        if (view.innerLeftNode) setScreenImage(view.innerLeftNode, image, NO);
        if (view.innerRightNode) setScreenImage(view.innerRightNode, image, NO);
    }
}
void micro_device_view_reset(void *opaque) {
    MicroDeviceScene *view = (__bridge MicroDeviceScene *)opaque;
    view.yaw = 0; view.pitch = 0;
    view.deviceNode.eulerAngles = SCNVector3Make(0, 0, view.landscape ? -M_PI_2 : 0);
}
void micro_device_view_keyboard(void *opaque, bool attached) {
    MicroDeviceScene *view = (__bridge MicroDeviceScene *)opaque;
    if (view.keyboardNode) view.keyboardNode.hidden = !attached;
}
void micro_device_view_hinge(void *opaque, double angle) {
    MicroDeviceScene *view = (__bridge MicroDeviceScene *)opaque;
    if (view.wingNode && isfinite(angle)) {
        double radians = (180.0-fmax(0,fmin(180,angle)))*M_PI/(view.rightWingNode ? 360.0 : 180.0);
        view.wingNode.eulerAngles = SCNVector3Make(0, (float)radians, 0);
        if (view.rightWingNode) view.rightWingNode.eulerAngles = SCNVector3Make(0, (float)-radians, 0);
    }
}
void micro_device_view_disconnect(void *opaque) {
    MicroDeviceScene *view = (__bridge MicroDeviceScene *)opaque;
    view.input = NULL; view.bridgeContext = NULL;
    [view removeFromSuperview];
}
bool micro_device_view_is_metal(void *opaque) {
    MicroDeviceScene *view = (__bridge MicroDeviceScene *)opaque;
    return view.renderingAPI == SCNRenderingAPIMetal;
}
bool micro_device_view_test_gesture(void *opaque, double x1, double y1, double x2, double y2) {
    MicroDeviceScene *view = (__bridge MicroDeviceScene *)opaque;
    if (!view.window) return false;
    NSPoint start = NSMakePoint(x1 * view.bounds.size.width, (1-y1) * view.bounds.size.height);
    NSPoint end = NSMakePoint(x2 * view.bounds.size.width, (1-y2) * view.bounds.size.height);
    if (![view screenAt:start] || ![view screenAt:end]) return false;
    start = [view convertPoint:start toView:nil];
    end = [view convertPoint:end toView:nil];
    NSEvent *down = [NSEvent mouseEventWithType:NSEventTypeLeftMouseDown location:start modifierFlags:0 timestamp:0 windowNumber:view.window.windowNumber context:nil eventNumber:1 clickCount:1 pressure:1];
    NSEvent *up = [NSEvent mouseEventWithType:NSEventTypeLeftMouseUp location:end modifierFlags:0 timestamp:0 windowNumber:view.window.windowNumber context:nil eventNumber:2 clickCount:1 pressure:0];
    [view mouseDown:down];
    [view mouseUp:up];
    return true;
}

bool micro_device_view_test_pointer(void *opaque, int phase, double x, double y) {
    MicroDeviceScene *view = (__bridge MicroDeviceScene *)opaque;
    if (!view.window) return false;
    NSPoint point = NSMakePoint(x * view.bounds.size.width, (1-y) * view.bounds.size.height);
    if (phase == 0 && ![view screenAt:point]) return false;
    point = [view convertPoint:point toView:nil];
    NSEventType type = phase == 0 ? NSEventTypeLeftMouseDown : phase == 1 ? NSEventTypeLeftMouseDragged : NSEventTypeLeftMouseUp;
    NSEvent *event = [NSEvent mouseEventWithType:type location:point modifierFlags:0 timestamp:0 windowNumber:view.window.windowNumber context:nil eventNumber:1 clickCount:1 pressure:phase == 2 ? 0 : 1];
    if (phase == 0) [view mouseDown:event];
    else if (phase == 1) [view mouseDragged:event];
    else [view mouseUp:event];
    return true;
}
