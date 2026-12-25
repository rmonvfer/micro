#import <AppKit/AppKit.h>
#import <SceneKit/SceneKit.h>
#import "../src/device_bezel/native.m"

static int hostKeys = 0;
static int deviceKeys = 0;

@interface FocusTestHost : NSView
@end

@implementation FocusTestHost
- (BOOL)acceptsFirstResponder { return YES; }
- (void)mouseDown:(NSEvent *)event { (void)event; }
- (void)keyDown:(NSEvent *)event { (void)event; hostKeys++; }
@end

static void input(void *context, uint64_t generation, int kind, double x, double y,
                  double endX, double endY, const char *text) {
    if (kind == 2) deviceKeys++;
}

static void key(NSWindow *window) {
    NSEvent *event = [NSEvent keyEventWithType:NSEventTypeKeyDown location:NSZeroPoint
        modifierFlags:0 timestamp:0 windowNumber:window.windowNumber context:nil
        characters:@"a" charactersIgnoringModifiers:@"a" isARepeat:NO keyCode:0];
    [NSApp sendEvent:event];
}

static void click(NSWindow *window, NSPoint point) {
    for (NSEventType type = NSEventTypeLeftMouseDown; type <= NSEventTypeLeftMouseUp; type++) {
        NSEvent *event = [NSEvent mouseEventWithType:type location:point modifierFlags:0
            timestamp:0 windowNumber:window.windowNumber context:nil eventNumber:1
            clickCount:1 pressure:1];
        [NSApp sendEvent:event];
    }
}

int main(void) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        NSWindow *window = [[NSWindow alloc] initWithContentRect:NSMakeRect(0, 0, 500, 500)
            styleMask:NSWindowStyleMaskTitled backing:NSBackingStoreBuffered defer:NO];
        FocusTestHost *host = [[FocusTestHost alloc] initWithFrame:NSMakeRect(0, 0, 500, 500)];
        window.contentView = host;
        MicroDeviceScene *scene = (__bridge_transfer MicroDeviceScene *)micro_device_view_create(NULL, input);
        scene.frame = NSMakeRect(250, 0, 250, 500);
        [host addSubview:scene];
        [window makeKeyAndOrderFront:nil];
        [window makeFirstResponder:host];

        click(window, NSMakePoint(375, 250));
        if (window.firstResponder != scene) return 1;
        key(window);
        click(window, NSMakePoint(125, 250));
        if (window.firstResponder != host) return 2;
        key(window);
        if (deviceKeys != 1 || hostKeys != 1) return 3;

        click(window, NSMakePoint(375, 250));
        scene.hidden = YES;
        if (window.firstResponder != host) return 4;
        scene.hidden = NO;
        click(window, NSMakePoint(375, 250));
        micro_device_view_disconnect((__bridge void *)scene);
        if (window.firstResponder != host || scene.focusMonitor != nil) return 5;
        return 0;
    }
}
