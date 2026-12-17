package dev.nexa.runtime.portable;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.file.Files;
import java.nio.file.Path;

public final class NexaPortableBindings {
    private static native int nativeArbitrateLiveDeferral(int signalBits);
    private static native long nativeCreateRuntime(long initialGeneration);
    private static native int nativeLoadProgramAtRevision(long handle, ByteBuffer program, long generation, long revision);
    private static native int nativeProgramRevision(long handle, ByteBuffer outputRevision);
    private static native int nativeInvoke(long handle, long function, ByteBuffer result, ByteBuffer output);
    private static native void nativeDestroyRuntime(long handle);

    private static void expect(long got, long expected, String operation) {
        if (got != expected) throw new AssertionError(operation + ": " + got + " != " + expected);
    }
    private static ByteBuffer direct(byte[] bytes) {
        return ByteBuffer.allocateDirect(bytes.length).put(bytes).rewind();
    }
    public static void main(String[] args) throws Exception {
        System.loadLibrary("nexa_portable_bindings");
        expect(nativeArbitrateLiveDeferral(0), 0, "safe with no live deferral signals");
        expect(nativeArbitrateLiveDeferral(0x7f), 5, "native transition has highest deferral precedence");
        expect(nativeArbitrateLiveDeferral(0x7e), 2, "critical flow/async defers without a transition");
        expect(nativeArbitrateLiveDeferral(1 << 7), -1, "reject unknown deferral signal");
        NexaPortableUpdateStoreBindings.rejectMalformedOpen();
        long handle = nativeCreateRuntime(0);
        if (handle == 0) throw new AssertionError("runtime creation returned null");
        try {
            byte[] program = Files.readAllBytes(Path.of(args[0]));
            expect(nativeLoadProgramAtRevision(handle, ByteBuffer.wrap(program), 1, 23), 2, "reject non-direct buffer");
            expect(nativeLoadProgramAtRevision(handle, direct(program), 1, 23), 0, "load valid program");
            ByteBuffer revision = ByteBuffer.allocateDirect(8).order(ByteOrder.LITTLE_ENDIAN);
            expect(nativeProgramRevision(handle, revision), 0, "first revision status");
            expect(revision.getLong(0), 23, "first revision");
            ByteBuffer result = ByteBuffer.allocateDirect(16).order(ByteOrder.LITTLE_ENDIAN);
            ByteBuffer blob = ByteBuffer.allocateDirect(8);
            for (long expected : new long[]{20, 80}) {
                expect(nativeInvoke(handle, 78, result, blob), 0, "invoke stateful entry");
                expect(result.get(0), 2, "I32 tag");
                expect(result.getLong(4), expected, "committed stateful result");
            }
            expect(nativeLoadProgramAtRevision(handle, direct(new byte[]{1, 2, 3}), 2, 24), 9, "reject malformed .nxb");
            expect(nativeProgramRevision(handle, revision), 0, "revision after rejection status");
            expect(revision.getLong(0), 23, "revision unchanged after rejection");
            expect(nativeInvoke(handle, 78, result, blob), 0, "invoke after rejection");
            expect(result.getLong(4), 320, "previous generation state preserved");
            System.out.println("PASS Linux JNI smoke: verified load, stateful invoke, unchanged state on rejected bytecode, bad OTA open rejected, common Live deferral arbitrated");
        } finally {
            nativeDestroyRuntime(handle);
        }
    }
}

final class NexaPortableUpdateStoreBindings {
    private static native int nativeOpen(
            ByteBuffer directory, ByteBuffer baseline, long baselineSequence, int activation,
            ByteBuffer app, ByteBuffer channel, ByteBuffer host, int vmAbi, int renderContract,
            int bytecodeMajor, int bytecodeMinor, long minimumSequence, ByteBuffer[] keyIds,
            ByteBuffer[] keyPublicKeys, long[] validFrom, long[] revokedAt, boolean[] hasRevokedAt,
            ByteBuffer[] capabilityIds, int[] capabilityAbis, ByteBuffer store);

    static void rejectMalformedOpen() {
        int status = nativeOpen(null, null, 0, 0, null, null, null, 13, 1, 1, 0, 0,
                null, null, null, null, null, null, null, null);
        if (status != 3) throw new AssertionError("malformed OTA store open returned " + status);
    }
}
