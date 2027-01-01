package dev.horizonlab.parity;

import com.google.gson.JsonParser;
import com.mojang.serialization.JsonOps;
import java.io.PrintWriter;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Holder;
import net.minecraft.core.particles.ParticleOptions;
import net.minecraft.resources.RegistryOps;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.util.RandomSource;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.EntityDimensions;
import net.minecraft.world.entity.decoration.ArmorStand;
import net.minecraft.world.item.enchantment.effects.EnchantmentEntityEffect;
import net.minecraft.world.item.enchantment.effects.ReplaceBlock;
import net.minecraft.world.item.enchantment.effects.SetBlockProperties;
import net.minecraft.world.item.enchantment.effects.SpawnParticlesEffect;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.gameevent.GameEvent;
import net.minecraft.world.phys.Vec3;

/** Apply the three vanilla effects to a single block and record one outgoing particle packet. */
public final class VanillaEnchantmentWorldOracle {
    static final class Actor extends ArmorStand {
        RandomSource rng;
        Actor() { super(null, null); }
        @Override public RandomSource getRandom() { return rng; }
        @Override public Vec3 getKnownMovement() { return new Vec3(0.125, -0.25, 0.875); }
    }

    static final class World extends ServerLevel {
        Actor actor;
        BlockState state;
        BlockPos written;
        String event;
        String particle;
        World() { super(null, null, null, null, null, null, List.of(), false); }

        @Override public BlockState getBlockState(BlockPos pos) { return state; }
        @Override public boolean setBlockAndUpdate(BlockPos pos, BlockState next) {
            if (next == state) return false;
            state = next;
            written = pos;
            return true;
        }

        @Override public void gameEvent(Holder<GameEvent> type, Vec3 pos, GameEvent.Context context) {
            if (context.sourceEntity() != actor || context.affectedState() != null
                || !pos.equals(Vec3.atCenterOf(written))) throw new AssertionError(context);
            event = type.unwrapKey().orElseThrow().identifier().toString();
        }

        @Override public <T extends ParticleOptions> int sendParticles(T type, double x, double y, double z,
            int count, double dx, double dy, double dz, double speed) {
            if (count != 0) throw new AssertionError(count);
            particle = String.format("%016x %016x %016x %016x %016x %016x %016x",
                Double.doubleToLongBits(x), Double.doubleToLongBits(y), Double.doubleToLongBits(z),
                Double.doubleToLongBits(dx), Double.doubleToLongBits(dy), Double.doubleToLongBits(dz),
                Double.doubleToLongBits(speed));
            return 0;
        }

        String result() {
            if (particle != null) return particle;
            if (written == null) return "skip";
            return written.getX() + "," + written.getY() + "," + written.getZ() + " "
                + VanillaBlockTransformerOracle.describe(state) + " " + event;
        }
    }

    public static void main(String[] args) throws Exception {
        ParityData.init();
        var ops = RegistryOps.create(JsonOps.INSTANCE, ParityData.lookup);
        var allocator = Class.forName("sun.misc.Unsafe");
        var field = allocator.getDeclaredField("theUnsafe");
        field.setAccessible(true);
        var unsafe = field.get(null);
        var allocate = allocator.getMethod("allocateInstance", Class.class);
        var world = (World) allocate.invoke(unsafe, World.class);
        var actor = (Actor) allocate.invoke(unsafe, Actor.class);
        world.actor = actor;
        var level = Entity.class.getDeclaredField("level");
        level.setAccessible(true);
        level.set(actor, world);
        var dimensions = Entity.class.getDeclaredField("dimensions");
        dimensions.setAccessible(true);
        dimensions.set(actor, EntityDimensions.scalable(0.6F, 1.8F));
        var origin = new Vec3(-0.125, 70.875, 8.75);
        try (var lines = Files.newBufferedReader(Path.of(args[0]));
             var out = new PrintWriter(Files.newBufferedWriter(Path.of(args[1])))) {
            String line;
            while ((line = lines.readLine()) != null) {
                var input = JsonParser.parseString(line).getAsJsonObject();
                actor.rng = RandomSource.create(input.get("seed").getAsLong());
                world.state = VanillaBlockTransformerOracle.parse(input.get("old").getAsString());
                world.written = null;
                world.event = "-";
                world.particle = null;
                var effect = EnchantmentEntityEffect.CODEC.parse(ops, input.get("effect")).getOrThrow();
                if (!(effect instanceof ReplaceBlock || effect instanceof SetBlockProperties
                        || effect instanceof SpawnParticlesEffect)) throw new IllegalArgumentException(line);
                effect.apply(world, 1, null, actor, origin);
                out.println(world.result() + " " + actor.rng.nextLong());
            }
        }
        System.exit(0);
    }
}
