static xpc_object_t hingeRequest(NSString *identifier, NSUUID *channel) {
    NSBundle *bundle = [NSBundle bundleWithPath:@"/Library/Developer/PrivateFrameworks/CoreDevice.framework"];
    NSString *version = [bundle objectForInfoDictionaryKey:@"CFBundleVersion"];
    if (![version isKindOfClass:NSString.class] || !version.length) return nil;
    xpc_object_t components = xpc_array_create(NULL, 0);
    for (NSString *part in [version componentsSeparatedByString:@"."]) {
        NSScanner *number = [NSScanner scannerWithString:part];
        unsigned long long parsed;
        if (![number scanUnsignedLongLong:&parsed] || !number.isAtEnd) return nil;
        xpc_array_set_uint64(components, XPC_ARRAY_APPEND, parsed);
    }
    xpc_object_t hostVersion = xpc_dictionary_create(NULL, NULL, 0);
    xpc_dictionary_set_value(hostVersion, "components", components);
    xpc_dictionary_set_int64(hostVersion, "originalComponentsCount", xpc_array_get_count(components));
    xpc_dictionary_set_string(hostVersion, "stringValue", version.UTF8String);

    xpc_object_t converter = xpc_dictionary_create(NULL, NULL, 0);
    xpc_dictionary_set_double(converter, "constant", 0.);
    xpc_dictionary_set_double(converter, "coefficient", 1.);
    xpc_object_t unit = xpc_dictionary_create(NULL, NULL, 0);
    xpc_dictionary_set_string(unit, "symbol", "°");
    xpc_dictionary_set_value(unit, "converter", converter);
    xpc_object_t threshold = xpc_dictionary_create(NULL, NULL, 0);
    xpc_dictionary_set_double(threshold, "value", 0.1);
    xpc_dictionary_set_value(threshold, "unit", unit);
    xpc_object_t interval = xpc_array_create(NULL, 0);
    xpc_array_set_int64(interval, XPC_ARRAY_APPEND, 0);
    xpc_array_set_uint64(interval, XPC_ARRAY_APPEND, 100000000000000000ULL);
    xpc_object_t frequency = xpc_dictionary_create(NULL, NULL, 0);
    xpc_dictionary_set_value(frequency, "changeThreshold", threshold);
    xpc_dictionary_set_value(frequency, "updateInterval", interval);
    xpc_object_t proxy = xpc_dictionary_create(NULL, NULL, 0);
    uuid_t channelBytes;
    [channel getUUIDBytes:channelBytes];
    xpc_dictionary_set_uuid(proxy, "sideChannel", channelBytes);
    xpc_object_t input = xpc_dictionary_create(NULL, NULL, 0);
    xpc_dictionary_set_value(input, "actualInput", frequency);
    xpc_dictionary_set_value(input, "streamProxy", proxy);
    xpc_object_t request = xpc_dictionary_create(NULL, NULL, 0);
    xpc_dictionary_set_string(request, "CoreDevice.actionIdentifier", "com.apple.coredevice.action.streamhingeangle");
    xpc_dictionary_set_string(request, "CoreDevice.deviceIdentifier", identifier.UTF8String);
    xpc_dictionary_set_string(request, "CoreDevice.invocationIdentifier", NSUUID.UUID.UUIDString.UTF8String);
    xpc_dictionary_set_int64(request, "CoreDevice.CoreDeviceDDIProtocolVersion", 1);
    xpc_dictionary_set_value(request, "CoreDevice.coreDeviceVersion", hostVersion);
    xpc_dictionary_set_value(request, "CoreDevice.input", input);
    return request;
}

static double hingeSample(xpc_object_t event, NSString *channel, NSTimeInterval since) {
    if (xpc_get_type(event) != XPC_TYPE_DICTIONARY) return NAN;
    const char *replyChannel = xpc_dictionary_get_string(event, "XPCSideChannel.uniqueIdentifier");
    if (!replyChannel || strcmp(replyChannel, channel.UTF8String) != 0) return NAN;
    xpc_object_t status = xpc_dictionary_get_dictionary(event, "CoreDevice.XPCMessageKey.sideChannelStatus");
    xpc_object_t pushing = status ? xpc_dictionary_get_dictionary(status, "pushing") : nil;
    xpc_object_t samples = pushing ? xpc_dictionary_get_array(pushing, "elements") : nil;
    if (!samples || xpc_array_get_count(samples) > 64) return NAN;
    double latest = since;
    double result = NAN;
    for (size_t index = 0; index < xpc_array_get_count(samples); index++) {
        xpc_object_t sample = xpc_array_get_dictionary(samples, index);
        if (!sample || !xpc_dictionary_get_bool(sample, "isAngleValid")) continue;
        double timestamp = xpc_dictionary_get_double(sample, "timestamp");
        xpc_object_t angle = xpc_dictionary_get_dictionary(sample, "angle");
        if (!(timestamp >= latest && timestamp <= NSProcessInfo.processInfo.systemUptime) || !angle) continue;
        xpc_object_t val = xpc_dictionary_get_value(angle, "value");
        xpc_object_t unit = xpc_dictionary_get_dictionary(angle, "unit");
        const char *units = unit ? xpc_dictionary_get_string(unit, "symbol") : NULL;
        if (!units || strcmp(units, "°") != 0 || !val || xpc_get_type(val) != XPC_TYPE_DOUBLE) continue;
        double value = xpc_double_get_value(val);
        if (!(value >= 0. && value <= 180.)) continue;
        result = value;
        latest = timestamp;
    }
    return result;
}

static int readHinge(id device, NSString *identifier) {
    NSUUID *channel = NSUUID.UUID;
    xpc_object_t request = hingeRequest(identifier, channel);
    if (!request) return fail(@"Xcode CoreDevice is unavailable for Simulator hinge discovery.");
    NSTimeInterval since = NSProcessInfo.processInfo.systemUptime;
    dispatch_semaphore_t done = dispatch_semaphore_create(0);
    dispatch_queue_t queue = dispatch_queue_create("micro.simulator.motion", DISPATCH_QUEUE_SERIAL);
    __block double measured = NAN;
    __block double confirmed = NAN;
    xpc_connection_t connection = deviceConnection(device, "com.apple.coredevice.feature.monitormotion", queue,
        ^(xpc_object_t event) {
            if (xpc_get_type(event) != XPC_TYPE_DICTIONARY) return;
            xpc_object_t reply = xpc_dictionary_create_reply(event);
            if (!reply) return;
            double sample = hingeSample(event, channel.UUIDString, since);
            if (isfinite(sample)) measured = sample;
            xpc_dictionary_set_bool(reply, "CoreDevice.XPCMessageKey.cancellationRequested", isfinite(measured));
            xpc_connection_t peer = xpc_dictionary_get_remote_connection(event);
            if (peer) xpc_connection_send_message(peer, reply);
        });
    if (!connection) return fail(@"This Simulator runtime has no hinge service.");
    xpc_connection_send_message_with_reply(connection, request, queue, ^(xpc_object_t reply) {
        if (xpc_get_type(reply) == XPC_TYPE_DICTIONARY &&
            !xpc_dictionary_get_value(reply, "CoreDevice.error") &&
             xpc_dictionary_get_dictionary(reply, "CoreDevice.output")) confirmed = measured;
        dispatch_semaphore_signal(done);
    });
    bool replied = dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 3 * NSEC_PER_SEC)) == 0;
    xpc_connection_cancel(connection);
    if (!replied || !isfinite(confirmed)) return fail(@"This Simulator did not report a hinge angle.");
    printf("{\"angle\":%.4f}\n", confirmed);
    return 0;
}

static int writeHinge(id device, NSString *argument) {
    NSScanner *scanner = [NSScanner scannerWithString:argument];
    double angle;
    if (![scanner scanDouble:&angle] || !scanner.isAtEnd || !(angle >= 0. && angle <= 180.)) {
        return fail(@"The Simulator hinge angle must be between 0 and 180 degrees.");
    }
    return motionControl(device, @"hinge-slider-control", @"range", @(angle)) ?
        0 : fail(@"The Simulator did not accept the hinge angle.");
}
