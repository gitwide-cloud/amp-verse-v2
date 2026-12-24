package cloud.gitwide.ampverse.addon;
import cloud.gitwide.ampverse.addon.IAmpHost;
import android.os.ParcelFileDescriptor;
interface IAmpAddon {
    byte[] call(in byte[] envelope);
    void subscribe(IAmpHost host);
    void stop();
    byte[] callFile(in byte[] envelope, in ParcelFileDescriptor file);
}
