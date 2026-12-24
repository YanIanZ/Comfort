#include <enet/enet.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int run_connect_only(enet_uint16 port) {
    ENetHost *client = enet_host_create(NULL, 1, 1, 0, 0);
    if (!client) {
        return 2;
    }
    ENetAddress destination;
    enet_address_set_host_ip(&destination, "127.0.0.1");
    destination.port = port;
    if (!enet_host_connect(client, &destination, 1, 0)) {
        enet_host_destroy(client);
        return 3;
    }
    enet_host_flush(client);
    printf("reference ENet %u\n", (unsigned)enet_linked_version());
    enet_host_destroy(client);
    return 0;
}

static int run_full_session(enet_uint16 port) {
    ENetHost *client = enet_host_create(NULL, 1, 2, 0, 0);
    if (!client) {
        return 2;
    }
    ENetAddress destination;
    enet_address_set_host_ip(&destination, "127.0.0.1");
    destination.port = port;
    ENetPeer *peer = enet_host_connect(client, &destination, 2, 0xC0FF1100U);
    if (!peer) {
        enet_host_destroy(client);
        return 3;
    }

    ENetEvent event;
    int connected = 0;
    int got_reliable = 0;
    int got_unreliable = 0;

    for (int step = 0; step < 60; ++step) {
        while (enet_host_service(client, &event, 40) > 0) {
            if (event.type == ENET_EVENT_TYPE_CONNECT) {
                connected = 1;
                const char *rel = "hello-from-c-reliable";
                ENetPacket *p0 = enet_packet_create(rel, strlen(rel), ENET_PACKET_FLAG_RELIABLE);
                enet_peer_send(peer, 0, p0);

                const char *unrel = "hello-from-c-unreliable";
                ENetPacket *p1 = enet_packet_create(unrel, strlen(unrel), 0);
                enet_peer_send(peer, 1, p1);
                enet_host_flush(client);
            } else if (event.type == ENET_EVENT_TYPE_RECEIVE) {
                if (event.channelID == 0 &&
                    event.packet->dataLength == strlen("reply-from-rust-reliable") &&
                    memcmp(event.packet->data, "reply-from-rust-reliable", event.packet->dataLength) == 0) {
                    got_reliable = 1;
                } else if (event.channelID == 1 &&
                           event.packet->dataLength == strlen("reply-from-rust-unreliable") &&
                           memcmp(event.packet->data, "reply-from-rust-unreliable", event.packet->dataLength) == 0) {
                    got_unreliable = 1;
                }
                enet_packet_destroy(event.packet);
            } else if (event.type == ENET_EVENT_TYPE_DISCONNECT) {
                enet_host_destroy(client);
                return (connected && got_reliable && got_unreliable) ? 0 : 5;
            }
        }
        if (connected && got_reliable && got_unreliable) {
            enet_peer_disconnect(peer, 0x00C0FFEEU);
            enet_host_flush(client);
            while (enet_host_service(client, &event, 50) > 0) {
                if (event.type == ENET_EVENT_TYPE_RECEIVE) {
                    enet_packet_destroy(event.packet);
                } else if (event.type == ENET_EVENT_TYPE_DISCONNECT) {
                    break;
                }
            }
            enet_host_destroy(client);
            return 0;
        }
    }

    enet_host_destroy(client);
    return 4;
}

int main(int argc, char **argv) {
    if (enet_initialize() != 0) {
        return 1;
    }
    int rc = 1;
    if (argc == 2) {
        rc = run_connect_only((enet_uint16)strtoul(argv[1], NULL, 10));
    } else if (argc == 3 && strcmp(argv[1], "--full-session") == 0) {
        rc = run_full_session((enet_uint16)strtoul(argv[2], NULL, 10));
    }
    enet_deinitialize();
    return rc;
}
