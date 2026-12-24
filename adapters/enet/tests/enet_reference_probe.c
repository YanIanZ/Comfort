#include <enet/enet.h>
#include <stdio.h>
#include <stdlib.h>

int main(int argc, char **argv) {
    if (argc != 2 || enet_initialize() != 0) {
        return 1;
    }
    ENetHost *client = enet_host_create(NULL, 1, 1, 0, 0);
    if (!client) {
        enet_deinitialize();
        return 2;
    }
    ENetAddress destination;
    enet_address_set_host_ip(&destination, "127.0.0.1");
    destination.port = (enet_uint16)strtoul(argv[1], NULL, 10);
    if (!enet_host_connect(client, &destination, 1, 0)) {
        enet_host_destroy(client);
        enet_deinitialize();
        return 3;
    }
    enet_host_flush(client);
    printf("reference ENet %u\n", (unsigned)enet_linked_version());
    enet_host_destroy(client);
    enet_deinitialize();
    return 0;
}
