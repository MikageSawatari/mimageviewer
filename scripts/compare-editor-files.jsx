// Photoshop 2025 / ExtendScript (ES3). Called only by compare-editor-files.ps1.
function runComparison(argv) {
    if (app.documents.length !== 0) {
        throw new Error("Photoshop already has open documents");
    }
    if (argv.length !== 3 || (argv[1] !== "small" && argv[1] !== "large")) {
        throw new Error("Expected output folder and small or large");
    }
    var folder = new Folder(argv[0]);
    var setName = argv[1];
    var only = argv[2];
    var srgb = "sRGB IEC61966-2.1";
    var owned = [];
    var oldDialogs = app.displayDialogs;
    var log = new File(folder.fsName + "/make-result.tsv");
    var missing = [];

    function s(name) { return stringIDToTypeID(name); }
    function c(name) { return charIDToTypeID(name); }
    function px(value) { return new UnitValue(value, "px"); }
    function output(name) { return new File(folder.fsName + "/" + name); }
    function removeOutput(name) {
        var file = output(name);
        if (file.exists && !file.remove()) { throw new Error("Cannot remove " + name); }
        return file;
    }
    // Document references do not compare reliably, so ownership goes by document id.
    function track(doc) { owned.push({ doc: doc, id: doc.id }); return doc; }
    function close(doc) {
        var id = doc.id;
        doc.close(SaveOptions.DONOTSAVECHANGES);
        for (var i = 0; i < owned.length; i++) {
            if (owned[i].id === id) { owned.splice(i, 1); return; }
        }
    }
    function cleanup() {
        // Drop each entry first, so one invalid document cannot block the rest.
        var failure = null;
        while (owned.length) {
            try { owned.pop().doc.close(SaveOptions.DONOTSAVECHANGES); } catch (e) { failure = e; }
        }
        if (failure) { throw failure; }
    }
    function assignProfile(doc, profile) {
        app.activeDocument = doc;
        var assigned = false;
        try { doc.colorProfileName = profile; assigned = doc.colorProfileName === profile; }
        catch (e) { /* Use Assign Profile below. */ }
        if (!assigned) {
            var desc = new ActionDescriptor();
            desc.putString(s("profile"), profile);
            executeAction(s("assignProfile"), desc, DialogModes.NO);
        }
        if (doc.colorProfileName !== profile) { throw new Error("Profile assignment failed: " + profile); }
    }
    // Opening a file that is already open returns the same document, so layer
    // material comes from separate copies of the source images.
    function openSource(alpha, forLayer) {
        var file = (forLayer ? "layer-" : "") + (alpha ? "alpha.png" : "base.png");
        var doc = track(app.open(output(file)));
        assignProfile(doc, srgb);
        if (alpha) {
            if (doc.activeLayer.isBackgroundLayer) { doc.activeLayer.isBackgroundLayer = false; }
        } else {
            doc.flatten();
        }
        return doc;
    }
    function saveEditor(doc, name, psb, compatibility, embed) {
        app.activeDocument = doc;
        var desc = new ActionDescriptor();
        var format = new ActionDescriptor();
        format.putBoolean(s("maximizeCompatibility"), compatibility);
        desc.putObject(s("as"), s(psb ? "largeDocumentFormat" : "photoshop35Format"), format);
        desc.putPath(s("in"), removeOutput(name + (psb ? ".psb" : ".psd")));
        desc.putBoolean(c("EmbP"), embed);
        desc.putBoolean(s("maximizeCompatibility"), compatibility);
        desc.putBoolean(s("copy"), false);
        executeAction(s("save"), desc, DialogModes.NO);
    }
    function savePng(doc, name, intent, bpc, profile) {
        app.activeDocument = doc;
        var copy = track(doc.duplicate(name + "_reference", true));
        try {
            app.activeDocument = copy;
            for (var i = copy.channels.length - 1; i >= 0; i--) {
                if (copy.channels[i].kind !== ChannelType.COMPONENT) { copy.channels[i].remove(); }
            }
            if (profile) { assignProfile(copy, profile); }
            if (intent !== null) { copy.convertProfile(srgb, intent, bpc, false); }
            var options = new PNGSaveOptions();
            options.interlaced = false;
            copy.saveAs(removeOutput(name + ".png"), options, true, Extension.LOWERCASE);
        } finally { close(copy); app.activeDocument = doc; }
    }
    function selectRect(left, top, right, bottom) {
        var desc = new ActionDescriptor();
        var ref = new ActionReference();
        ref.putProperty(s("channel"), s("selection"));
        desc.putReference(s("null"), ref);
        var rect = new ActionDescriptor();
        rect.putUnitDouble(s("top"), s("pixelsUnit"), top);
        rect.putUnitDouble(s("left"), s("pixelsUnit"), left);
        rect.putUnitDouble(s("bottom"), s("pixelsUnit"), bottom);
        rect.putUnitDouble(s("right"), s("pixelsUnit"), right);
        desc.putObject(s("to"), s("rectangle"), rect);
        executeAction(s("set"), desc, DialogModes.NO);
    }
    function savedSelection(doc) {
        app.activeDocument = doc;
        selectRect(23, 41, 377, 268);
        var channel = doc.channels.add();
        channel.name = "Saved rectangle";
        doc.selection.store(channel, SelectionType.REPLACE);
        doc.activeChannels = doc.componentChannels;
        doc.selection.deselect();
    }
    function feature(name, action) {
        try { action(); } catch (e) { missing.push("missing: " + name + " (" + e + ")"); }
    }
    function sourceLayer(doc, alpha, name) {
        var source = openSource(alpha, true);
        try {
            if (source.activeLayer.isBackgroundLayer) { source.activeLayer.isBackgroundLayer = false; }
            source.activeLayer.duplicate(doc, ElementPlacement.PLACEATBEGINNING);
            app.activeDocument = doc;
            // Duplicating into another document returns nothing; the copy is the top layer.
            var layer = doc.layers[0];
            doc.activeLayer = layer;
            layer.name = name;
            return layer;
        } finally { close(source); app.activeDocument = doc; }
    }
    function layerMask(doc) {
        selectRect(41, 19, 553, 312);
        try {
            var desc = new ActionDescriptor();
            desc.putClass(c("Nw  "), c("Chnl"));
            var ref = new ActionReference();
            ref.putEnumerated(c("Chnl"), c("Chnl"), c("Msk "));
            desc.putReference(c("At  "), ref);
            desc.putEnumerated(c("Usng"), c("UsrM"), c("RvlS"));
            executeAction(c("Mk  "), desc, DialogModes.NO);
        } finally { doc.selection.deselect(); doc.activeChannels = doc.componentChannels; }
    }
    function adjustment() {
        var desc = new ActionDescriptor();
        var ref = new ActionReference();
        ref.putClass(s("adjustmentLayer"));
        desc.putReference(s("null"), ref);
        var layer = new ActionDescriptor();
        var settings = new ActionDescriptor();
        settings.putInteger(s("brightness"), 12);
        settings.putInteger(s("contrast"), 8);
        settings.putBoolean(s("useLegacy"), false);
        layer.putObject(s("type"), s("brightnessEvent"), settings);
        desc.putObject(s("using"), s("adjustmentLayer"), layer);
        executeAction(s("make"), desc, DialogModes.NO);
    }
    function shadow() {
        var desc = new ActionDescriptor();
        var ref = new ActionReference();
        ref.putProperty(s("property"), s("layerEffects"));
        ref.putEnumerated(s("layer"), s("ordinal"), s("targetEnum"));
        desc.putReference(s("null"), ref);
        var effects = new ActionDescriptor();
        effects.putUnitDouble(s("scale"), s("percentUnit"), 100);
        var effect = new ActionDescriptor();
        effect.putBoolean(s("enabled"), true);
        effect.putBoolean(s("present"), true);
        effect.putBoolean(s("showInDialog"), true);
        effect.putEnumerated(s("mode"), s("blendMode"), s("multiply"));
        var color = new ActionDescriptor();
        color.putDouble(s("red"), 15); color.putDouble(s("green"), 20); color.putDouble(s("blue"), 40);
        effect.putObject(s("color"), s("RGBColor"), color);
        effect.putUnitDouble(s("opacity"), s("percentUnit"), 75);
        effect.putBoolean(s("useGlobalAngle"), false);
        effect.putUnitDouble(s("localLightingAngle"), s("angleUnit"), 120);
        effect.putUnitDouble(s("distance"), s("pixelsUnit"), 8);
        effect.putUnitDouble(s("chokeMatte"), s("pixelsUnit"), 0);
        effect.putUnitDouble(s("blur"), s("pixelsUnit"), 6);
        effect.putUnitDouble(s("noise"), s("percentUnit"), 0);
        effects.putObject(s("dropShadow"), s("dropShadow"), effect);
        desc.putObject(s("to"), s("layerEffects"), effects);
        executeAction(s("set"), desc, DialogModes.NO);
    }
    function layered(doc) {
        var multiply = null, screen = null, overlay = null, clipped = null, text = null, group = null;
        feature("multiply", function () {
            multiply = sourceLayer(doc, true, "Multiply"); multiply.blendMode = BlendMode.MULTIPLY;
        });
        feature("opacity", function () { if (!multiply) { throw new Error("no multiply layer"); } multiply.opacity = 60; });
        feature("layer mask", function () { if (!multiply) { throw new Error("no multiply layer"); } doc.activeLayer = multiply; layerMask(doc); });
        feature("screen", function () { screen = sourceLayer(doc, true, "Screen"); screen.blendMode = BlendMode.SCREEN; });
        feature("clipping", function () {
            if (!screen) { throw new Error("no screen layer"); }
            clipped = sourceLayer(doc, false, "Clipped"); clipped.grouped = true;
        });
        feature("overlay", function () { overlay = sourceLayer(doc, true, "Overlay"); overlay.blendMode = BlendMode.OVERLAY; });
        feature("adjustment", adjustment);
        feature("text", function () {
            text = doc.artLayers.add(); text.kind = LayerKind.TEXT;
            text.textItem.contents = "PSD comparison";
            text.textItem.font = "ArialMT";
            text.textItem.size = new UnitValue(28, "pt");
            text.textItem.position = [px(70), px(100)];
            var color = new SolidColor(); color.rgb.red = 245; color.rgb.green = 220; color.rgb.blue = 40;
            text.textItem.color = color;
        });
        feature("group", function () {
            group = doc.layerSets.add(); group.name = "Sample group";
            if (!text) { throw new Error("no text layer"); }
            text.move(group, ElementPlacement.INSIDE);
        });
        feature("drop shadow", function () { if (!text) { throw new Error("no text layer"); } doc.activeLayer = text; shadow(); });
    }

    // Each call owns only its documents and its named output files.
    function sample(name, psb, action) {
        if (only && ("," + only + ",").indexOf("," + name + ",") < 0) { return; }
        var start = new Date().getTime();
        var status = "ok";
        var message = "";
        missing = [];
        try {
            removeOutput(name + (psb ? ".psb" : ".psd"));
            removeOutput(name + ".png");
            removeOutput(name + "_perceptual.png");
            action();
        } catch (e) { status = "error"; message = String(e); }
        finally {
            try { cleanup(); } catch (e2) { status = "error"; message += " close: " + e2; }
            if (setName === "large") {
                try { app.purge(PurgeTarget.HISTORYCACHES); } catch (e3) { status = "error"; message += " purge: " + e3; }
            }
            if (missing.length) { message += " " + missing.join("; "); }
            log.encoding = "UTF-8";
            if (!log.open("a")) { throw new Error("Cannot append make-result.tsv"); }
            try { log.writeln(name + "\t" + status + "\t" + message.replace(/[\t\r\n]/g, " ") + "\t" + (new Date().getTime() - start)); }
            finally { log.close(); }
        }
    }
    function ordinary(name, alpha, change, psb, embed) {
        sample(name, psb, function () {
            var doc = openSource(alpha);
            if (change) { change(doc); }
            saveEditor(doc, name, psb, true, embed);
            savePng(doc, name, null, false);
        });
    }
    function floatSample(name, alpha) {
        sample(name, false, function () {
            var doc = openSource(alpha);
            savePng(doc, name, null, false);
            doc.bitsPerChannel = BitsPerChannelType.THIRTYTWO;
            saveEditor(doc, name, false, true, true);
        });
    }
    function cmykSample(name, sixteen, embed) {
        sample(name, false, function () {
            var doc = openSource(false);
            if (sixteen) { doc.bitsPerChannel = BitsPerChannelType.SIXTEEN; }
            doc.changeMode(ChangeMode.CMYK);
            if (embed) {
                saveEditor(doc, name, false, true, true);
                savePng(doc, name, Intent.RELATIVECOLORIMETRIC, true);
                savePng(doc, name + "_perceptual", Intent.PERCEPTUAL, false);
            } else {
                var workingProfile = doc.colorProfileName;
                var tagged = track(doc.duplicate(name + "_tagged", true));
                try {
                    app.activeDocument = doc;
                    doc.colorProfileType = ColorProfile.NONE;
                    saveEditor(doc, name, false, true, false);
                    try { savePng(doc, name, Intent.RELATIVECOLORIMETRIC, true, workingProfile); }
                    catch (e) {
                        missing.push("working CMYK assignment fallback: " + e);
                        savePng(tagged, name, Intent.RELATIVECOLORIMETRIC, true);
                    }
                } finally { close(tagged); app.activeDocument = doc; }
            }
        });
    }
    function labSample(name, sixteen) {
        sample(name, false, function () {
            var doc = openSource(false);
            if (sixteen) { doc.bitsPerChannel = BitsPerChannelType.SIXTEEN; }
            doc.changeMode(ChangeMode.LAB);
            saveEditor(doc, name, false, true, false);
            savePng(doc, name, Intent.RELATIVECOLORIMETRIC, true);
        });
    }
    function bigSample(name, w, h, reference) {
        sample(name, true, function () {
            var doc = openSource(false);
            doc.resizeImage(px(w), px(h), undefined, ResampleMethod.NEARESTNEIGHBOR);
            saveEditor(doc, name, true, true, true);
            if (reference) { savePng(doc, name, null, false); }
        });
    }
    try {
        app.displayDialogs = DialogModes.NO;
        if (setName === "small") {
            ordinary("rgb8", false, null, false, true);
            ordinary("rgb8_layers", false, layered, false, true);
            ordinary("rgb8_alpha", true, null, false, true);
            ordinary("rgb8_selection", false, savedSelection, false, true);
            ordinary("rgb8_alpha_selection", true, savedSelection, false, true);
            ordinary("rgb8_adobergb", false, function (doc) { doc.convertProfile("Adobe RGB (1998)", Intent.RELATIVECOLORIMETRIC, true, false); }, false, true);
            ordinary("gray8", false, function (doc) { doc.changeMode(ChangeMode.GRAYSCALE); }, false, true);
            ordinary("gray8_alpha", true, function (doc) { doc.changeMode(ChangeMode.GRAYSCALE); }, false, true);
            ordinary("bitmap1", false, function (doc) {
                doc.changeMode(ChangeMode.GRAYSCALE);
                var options = new BitmapConversionOptions();
                options.method = BitmapConversionType.HALFTHRESHOLD;
                options.resolution = doc.resolution;
                doc.changeMode(ChangeMode.BITMAP, options);
            }, false, false);
            ordinary("indexed8", false, function (doc) {
                var options = new IndexedConversionOptions();
                options.palette = Palette.LOCALSELECTIVE;
                options.colors = 128;
                options.dither = Dither.NONE;
                options.transparency = false;
                options.forced = ForcedColors.NONE;
                doc.changeMode(ChangeMode.INDEXEDCOLOR, options);
            }, false, true);
            ordinary("rgb16", false, function (doc) { doc.bitsPerChannel = BitsPerChannelType.SIXTEEN; }, false, true);
            ordinary("rgb16_alpha", true, function (doc) { doc.bitsPerChannel = BitsPerChannelType.SIXTEEN; }, false, true);
            floatSample("rgb32", false);
            floatSample("rgb32_alpha", true);
            cmykSample("cmyk8", false, true);
            cmykSample("cmyk16", true, true);
            cmykSample("cmyk8_noicc", false, false);
            labSample("lab8", false);
            labSample("lab16", true);
            sample("multichannel", false, function () {
                var doc = openSource(false);
                doc.changeMode(ChangeMode.CMYK);
                doc.changeMode(ChangeMode.MULTICHANNEL);
                saveEditor(doc, "multichannel", false, true, false);
            });
            sample("no_compat", false, function () {
                var doc = openSource(false);
                sourceLayer(doc, true, "Above background");
                saveEditor(doc, "no_compat", false, false, true);
                // Read only: explains a sample that still contains merged data.
                missing.push("maximizeCompatibility preference: " + app.preferences.maximizeCompatibility);
            });
            ordinary("psb_rgb16_alpha", true, function (doc) { doc.bitsPerChannel = BitsPerChannelType.SIXTEEN; }, true, true);
        } else {
            bigSample("psb_wide", 32000, 600, true);
            bigSample("psb_big", 12000, 9000, true);
            bigSample("psb_over", 13000, 11000, false);
        }
    } finally {
        try { cleanup(); } finally { app.displayDialogs = oldDialogs; }
    }
    return "ok";
}

runComparison(compareArguments);
