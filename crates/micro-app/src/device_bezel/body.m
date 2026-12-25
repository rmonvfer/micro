#import <AppKit/AppKit.h>
#import "body.h"

typedef struct {
    CGFloat bezel, radius, screenRadius, depth;
    unsigned backColor;
    CGSize plate;
    CGPoint cameraInset;
    CGFloat lensRadius;
    CGPoint lenses[2];
    NSUInteger lensCount;
    CGPoint flash;
    BOOL hasFlash;
} BodyProfile;

static BodyProfile profileFor(NSInteger model) {
    if (model == 2 || model == 5 || model == 7) {
        return (BodyProfile){
            .bezel = .065, .radius = .105, .screenRadius = .045, .depth = .055,
            .backColor = model == 5 ? 0x697b80 : 0x9ca5af,
            .plate = {.19, .19}, .cameraInset = {.15, .15}, .lensRadius = .045,
            .lenses = {{0, 0}}, .lensCount = 1,
        };
    }
    if (model == 0) {
        return (BodyProfile){
            .bezel = .035, .radius = .115, .screenRadius = .08, .depth = .085,
            .backColor = 0x344449, .plate = {.24, .47}, .cameraInset = {.18, .29},
            .lensRadius = .056, .lenses = {{0, .11}, {0, -.11}}, .lensCount = 2,
            .flash = {.1, 0}, .hasFlash = YES,
        };
    }
    return (BodyProfile){
        .bezel = .055, .radius = .15, .screenRadius = .105, .depth = .085,
        .backColor = 0x424b5d, .plate = {.39, .44}, .cameraInset = {.25, .29},
        .lensRadius = .068, .lenses = {{-.08, .095}, {.08, -.095}}, .lensCount = 2,
        .flash = {.085, .11}, .hasFlash = YES,
    };
}

static SCNMaterial *finish(unsigned rgb, CGFloat metallic, CGFloat roughness) {
    SCNMaterial *m = [SCNMaterial material];
    m.lightingModelName = SCNLightingModelPhysicallyBased;
    m.diffuse.contents = [NSColor colorWithSRGBRed:((rgb >> 16) & 255) / 255.
                                             green:((rgb >> 8) & 255) / 255.
                                              blue:(rgb & 255) / 255. alpha:1];
    m.metalness.contents = @(metallic);
    m.roughness.contents = @(roughness);
    return m;
}

static SCNNode *part(SCNNode *parent, NSString *name, SCNGeometry *geometry,
                     SCNMaterial *material, CGFloat x, CGFloat y, CGFloat z) {
    geometry.materials = @[material];
    SCNNode *node = [SCNNode nodeWithGeometry:geometry];
    node.name = name;
    node.position = SCNVector3Make(x, y, z);
    [parent addChildNode:node];
    return node;
}

static SCNShape *rounded(CGFloat width, CGFloat height, CGFloat radius, CGFloat depth) {
    NSRect rect = NSMakeRect(-width / 2, -height / 2, width, height);
    NSBezierPath *path = [NSBezierPath bezierPathWithRoundedRect:rect xRadius:radius yRadius:radius];
    return [SCNShape shapeWithPath:path extrusionDepth:depth];
}

static void button(SCNNode *body, SCNMaterial *metal, CGFloat x, CGFloat y,
                   CGFloat width, CGFloat height, CGFloat depth) {
    SCNBox *box = [SCNBox boxWithWidth:width height:height length:depth * .65 chamferRadius:.008];
    part(body, @"button", box, metal, x, y, (.035 - depth) / 2);
}

static SCNNode *disc(SCNNode *parent, NSString *name, CGPoint point, CGFloat z,
                     CGFloat radius, CGFloat depth, SCNMaterial *material) {
    SCNCylinder *cylinder = [SCNCylinder cylinderWithRadius:radius height:depth];
    cylinder.radialSegmentCount = 32;
    SCNNode *node = part(parent, name, cylinder, material, point.x, point.y, z);
    node.eulerAngles = SCNVector3Make(M_PI_2, 0, 0);
    return node;
}

SCNNode *MicroDeviceBody(SCNNode *parent, CGFloat aspect, NSInteger model, CGSize *screenSize) {
    const BodyProfile p = profileFor(model);
    const CGFloat screenHeight = 2.2, screenWidth = screenHeight * MIN(aspect, 1 / aspect);
    const CGFloat width = screenWidth + p.bezel * 2, height = screenHeight + p.bezel * 2;
    const CGFloat backZ = .01 - p.depth;
    SCNNode *body = [SCNNode node];
    body.name = @"chassis";
    if (aspect > 1) body.eulerAngles = SCNVector3Make(0, 0, -M_PI_2);
    [parent addChildNode:body];

    SCNMaterial *metal = finish(0xb5bcc7, .88, .27), *back = finish(p.backColor, .45, .32);
    SCNMaterial *glass = finish(0x141820, .15, .2), *lens = finish(0x071326, .6, .12);
    glass.clearCoat.contents = @1;
    lens.clearCoat.contents = @1;
    SCNShape *edge = rounded(width, height, p.radius, p.depth);
    edge.chamferRadius = .012;
    part(body, @"edge", edge, metal, 0, 0, .025 - p.depth / 2);
    part(body, @"glass", rounded(width - .014, height - .014, p.radius - .01, .001), glass, 0, 0, .04);
    part(body, @"device-back", rounded(width - .012, height - .012, p.radius - .01, .001), back, 0, 0, backZ);

    CGFloat side = width / 2 + .015;
    if (model == 2 || model == 5 || model == 7) {
        button(body, metal, .5, height / 2 + .015, .15, .026, p.depth);
        button(body, metal, side, .78, .026, .13, p.depth);
        button(body, metal, side, .58, .026, .13, p.depth);
    } else if (model == 0) {
        button(body, metal, side, .2, .026, .24, p.depth);
        button(body, metal, side, .65, .026, .32, p.depth);
    } else {
        button(body, metal, side, .35, .026, .3, p.depth);
        button(body, metal, -side, .48, .026, .18, p.depth);
        button(body, metal, -side, .22, .026, .18, p.depth);
    }

    SCNNode *camera = [SCNNode node];
    camera.name = @"rear-camera";
    camera.position = SCNVector3Make(width / 2 - p.cameraInset.x, height / 2 - p.cameraInset.y, backZ + .001);
    camera.eulerAngles = SCNVector3Make(0, M_PI, 0);
    [body addChildNode:camera];
    SCNShape *plate = rounded(p.plate.width, p.plate.height, MIN(p.plate.width, p.plate.height) / 4, .025);
    plate.chamferRadius = .007;
    part(camera, @"camera-plate", plate, back, 0, 0, .0125);
    for (NSUInteger i = 0; i < p.lensCount; i++) {
        disc(camera, @"camera-ring", p.lenses[i], .0415, p.lensRadius + .014, .025, metal);
        disc(camera, @"camera-lens", p.lenses[i], .055, p.lensRadius, .001, lens);
    }
    if (p.hasFlash) disc(camera, @"flash", p.flash, .0325, .022, .001, finish(0xf2ead6, 0, .4));

    *screenSize = aspect > 1 ? CGSizeMake(screenHeight, screenWidth) : CGSizeMake(screenWidth, screenHeight);
    SCNPlane *screen = [SCNPlane planeWithWidth:screenSize->width height:screenSize->height];
    screen.cornerRadius = p.screenRadius;
    SCNMaterial *live = finish(0, 0, 1);
    live.lightingModelName = SCNLightingModelConstant;
    return part(parent, @"live-screen", screen, live, 0, 0, .043);
}
