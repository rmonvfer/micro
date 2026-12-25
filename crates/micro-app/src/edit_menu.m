#import <AppKit/AppKit.h>

@interface MicroEditTarget : NSObject
@property NSInteger choice;
@end

@implementation MicroEditTarget
- (void)choose:(NSMenuItem *)item {
    self.choice = item.tag;
}
@end

int micro_edit_menu(bool selection, bool content) {
    MicroEditTarget *target = [MicroEditTarget new];
    NSMenu *menu = [NSMenu new];
    menu.autoenablesItems = NO;
    NSArray *titles = @[@"Cut", @"Copy", @"Paste", @"Select All"];
    NSArray *keys = @[@"x", @"c", @"v", @"a"];
    for (NSInteger i = 0; i < titles.count; ++i) {
        if (i == 3) [menu addItem:NSMenuItem.separatorItem];
        NSMenuItem *item = [menu addItemWithTitle:titles[i]
                                          action:@selector(choose:)
                                   keyEquivalent:keys[i]];
        item.target = target;
        item.tag = i + 1;
        item.enabled = i < 2 ? selection : i == 2 || content;
    }
    [menu popUpMenuPositioningItem:nil atLocation:NSEvent.mouseLocation inView:nil];
    return (int)target.choice;
}
