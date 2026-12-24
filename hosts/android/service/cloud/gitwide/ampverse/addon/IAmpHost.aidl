package cloud.gitwide.ampverse.addon;
interface IAmpHost {
    void publish(in byte[] envelope);
    byte[] call(in byte[] envelope);
}
