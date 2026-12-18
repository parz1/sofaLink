package dev.livingroom.streamlab;
import java.nio.ByteBuffer;
import java.nio.file.Files;
import java.nio.file.Paths;
import java.util.Arrays;
public final class TelemetryPacketsTest {
    static void check(boolean ok){if(!ok)throw new AssertionError();}
    @org.junit.Test
    public void verify()throws Exception {
        java.nio.file.Path fixtures=Files.createDirectories(Paths.get(System.getProperty("telemetry.fixtures")));
        byte[] data=new byte[4097];Arrays.fill(data,(byte)123);
        byte[][] packets=TelemetryPackets.encode(data);
        byte[] restored=new byte[data.length];long id=ByteBuffer.wrap(packets[0]).getLong(4);
        for(int i=0;i<packets.length;i++) {
            check(packets[i].length<=1200);
            ByteBuffer b=ByteBuffer.wrap(packets[i]);check(b.getInt()==0x534c5431);
            check(b.getLong()==id);check(b.getShort()==i);check(b.getShort()==packets.length);
            check(b.getInt()==data.length);b.get(restored,i*1180,b.remaining());
            Files.write(fixtures.resolve("telemetry-"+i+".bin"),packets[i]);
        }
        check(Arrays.equals(data,restored));
        check(TelemetryPackets.encode(new byte[1200]).length==1);
        check(TelemetryPackets.encode(new byte[1201]).length==2);
        check(ByteBuffer.wrap(TelemetryPackets.encode(data)[0]).getLong(4)!=id);
        boolean rejected=false;try{TelemetryPackets.encode(new byte[16385]);}catch(IllegalArgumentException e){rejected=true;}
        check(rejected);System.out.println("Telemetry packet checks passed");
    }
}
