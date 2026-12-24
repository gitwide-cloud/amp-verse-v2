package cloud.gitwide.ampverse.v2;

import java.util.HashSet;
import java.util.Set;

/** Main looper only. A system browser probing the service is not an Auto connection. */
final class AutoProjection {
    static final String PACKAGE="com.google.android.projection.gearhead";
    private final Set<Object> clients=new HashSet<>();
    private long generation;

    boolean join(String name,Object client){
        if(!PACKAGE.equals(name) || !clients.add(client) || clients.size()!=1) return false;
        generation++;
        return true;
    }
    boolean leave(Object client){
        if(!clients.remove(client) || !clients.isEmpty()) return false;
        generation++;
        return true;
    }
    long generation(){return generation;}
    boolean active(){return !clients.isEmpty();}
    boolean current(long token){return active() && token==generation;}
}
