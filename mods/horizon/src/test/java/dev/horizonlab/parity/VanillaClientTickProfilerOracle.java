package dev.horizonlab.parity;

import java.io.*;
import java.util.*;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.screens.TitleScreen;
import net.minecraft.core.BlockPos;
import net.minecraft.core.registries.Registries;
import net.minecraft.util.profiling.*;
import net.minecraft.world.entity.decoration.ItemFrame;
import net.minecraft.world.item.Items;
import net.minecraft.world.level.*;
import net.minecraft.world.level.levelgen.WorldOptions;
import net.minecraft.world.level.levelgen.presets.WorldPresets;

/** Read the real F3+1 collector on the game thread. No replacement tickers or synthetic timings. */
public final class VanillaClientTickProfilerOracle {
    private static ContinuousProfiler chart(Minecraft mc) throws Exception {
        var field = Minecraft.class.getDeclaredField("fpsPieProfiler");
        field.setAccessible(true);
        return (ContinuousProfiler) field.get(mc);
    }

    private static String request(Minecraft mc, String line) throws Exception {
        if (!mc.isGameLoadFinished()) return "loading";
        if (line.equals("create")) {
            var settings = new LevelSettings("Oracle", GameType.CREATIVE,
                LevelSettings.DifficultySettings.DEFAULT, true, WorldDataConfiguration.DEFAULT);
            mc.createWorldOpenFlows().createFreshLevel("Oracle", settings, new WorldOptions(42L, false, false),
                provider -> provider.lookupOrThrow(Registries.WORLD_PRESET).getOrThrow(WorldPresets.FLAT)
                    .value().createWorldDimensions(), new TitleScreen());
            return "created";
        }
        if (line.equals("quit")) {
            mc.stop();
            return "bye";
        }
        if (mc.player == null || mc.level == null) return "menu";
        if (line.startsWith("/")) {
            mc.getConnection().sendCommand(line.substring(1));
            return "sent";
        }
        if (line.equals("on") || line.equals("off")) {
            if (mc.getDebugOverlay().showProfilerChart() != line.equals("on"))
                mc.getDebugOverlay().toggleProfilerChart();
        }
        if (line.startsWith("render ")) {
            mc.options.renderDistance().set(Integer.parseInt(line.substring(7)));
            mc.options.broadcastOptions();
        }
        if (line.startsWith("simulation "))
            mc.options.simulationDistance().set(Integer.parseInt(line.substring(11)));
        var p = chart(mc);
        var data = new TreeMap<String, Object>();
        data.put("tick", mc.level.getGameTime());
        data.put("chart", p.isEnabled());
        data.put("running", mc.level.tickRateManager().runsNormally());
        data.put("x", mc.player.getX());
        data.put("y", mc.player.getY());
        data.put("z", mc.player.getZ());
        data.put("yaw", mc.player.getYRot());
        data.put("render", mc.options.getEffectiveRenderDistance());
        data.put("simulation", mc.level.getServerSimulationDistance());
        if (line.equals("read") && p.isEnabled()) {
            var counts = new TreeMap<String, Long>();
            var origin = new BlockPos(8, 80, 8);
            boolean loaded = mc.level.getChunkSource().hasChunk(origin.getX() >> 4, origin.getZ() >> 4);
            data.put("loaded", loaded);
            if (loaded) {
                data.put("fixture", mc.level.getBlockState(origin).getBlock().toString());
                data.put("wall", mc.level.getBlockState(new BlockPos(8, 82, 4)).is(
                    net.minecraft.world.level.block.Blocks.OBSIDIAN));
            }
            boolean elytra = false;
            var passengers = new TreeSet<String>();
            for (var entity : mc.level.entitiesForRendering()) {
                if (entity.isPassenger()) passengers.add(entity.typeHolder().getRegisteredName());
                if (entity instanceof ItemFrame frame && frame.getItem().is(Items.ELYTRA))
                    elytra = true;
            }
            data.put("elytra", elytra);
            data.put("passengers", passengers);
            var collector = (ProfileCollector) p.getFiller();
            for (String path : List.of("root.tick.entities", "root.tick.blockEntities",
                    "root.frame.extract.level.entities", "root.frame.extract.level.blockEntities")) {
                String key = path.replace('.', ProfileResults.PATH_SEPARATOR);
                ProfilerPathEntry parent = collector.getEntry(key);
                if (parent == null) continue;
                counts.put(path, parent.getCount());
                for (var row : p.getResults().getTimes(key)) {
                    ProfilerPathEntry entry = collector.getEntry(key + ProfileResults.PATH_SEPARATOR + row.name);
                    if (entry != null) counts.put(path + "." + row.name, entry.getCount());
                }
            }
            data.put("counts", counts);
        }
        return new com.google.gson.Gson().toJson(data);
    }

    public static void main(String[] args) {
        Thread.ofPlatform().daemon().start(() -> {
            try (var in = new BufferedReader(new InputStreamReader(System.in))) {
                for (String s; (s = in.readLine()) != null;) {
                    final String command = s;
                    Minecraft mc = Minecraft.getInstance();
                    String result = mc == null ? "loading" : mc.submit(() -> {
                        try { return request(mc, command); }
                        catch (Exception e) { throw new RuntimeException(e); }
                    }).get();
                    System.out.println("ORACLE " + result);
                }
            } catch (Exception e) {
                e.printStackTrace();
                System.exit(2);
            }
        });
        net.minecraft.client.main.Main.main(args);
    }
}
