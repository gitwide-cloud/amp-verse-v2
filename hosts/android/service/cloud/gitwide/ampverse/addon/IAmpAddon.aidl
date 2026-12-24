package cloud.gitwide.ampverse.addon;
import cloud.gitwide.ampverse.addon.IAmpHost;
interface IAmpAddon {
    byte[] call(in byte[] envelope);
    void subscribe(IAmpHost host);
    void stop();
}
