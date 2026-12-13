# Network and firewall

## Ports

AntarShare uses two ports. You can change both in ⚙ Settings → Network, and changes apply immediately:

| Port | Default | Used for |
|---|---|---|
| Discovery (UDP) | 41816 | Finding devices. **Must be the same on every device.** |
| Transfer (TCP) | 41818 | Receiving files and messages. Can differ per device; each device announces its own. |

AntarShare never switches to another port on its own. If a port can't be used, for example because another program has it, a warning appears in the sidebar.

## Windows Firewall

Other PCs can only reach AntarShare when Windows Firewall lets them. The [installer](building.md#installer) sets this up. Without it, or after changing ports, open ⚙ Settings → Network on each PC and press **Allow** on the Windows Firewall card. Windows asks for permission once (a UAC prompt).

**Allow** (or the installer) runs `netsh` once with administrator rights. It removes every firewall rule for the running `.exe`, then adds three inbound rules, limited to the local subnets and valid for every network profile:

| Rule | Allows |
|---|---|
| AntarShare | the running `.exe` |
| AntarShare discovery (UDP) | the discovery port |
| AntarShare transfers (TCP) | the transfer port |

Removing the old rules matters: when Windows' own "allow access" prompt is dismissed, Windows adds *Block* rules for the program, and a Block rule always wins over an Allow rule. The rule for the program itself also stops Windows from asking again.

The card checks the rules each time Settings opens, so a copied or moved `.exe`, changed ports, or a Block rule Windows added for the program show up as "may be blocked" again.

Other firewalls need the two ports opened by hand.

## PCs with several IP addresses

A PC can have several addresses, for example one per IP series on a flat switched network (192.168.x.x, 172.16.x.x, 10.x.x.x, 169.254.x.x side by side). Each device announces all of its IPv4 addresses, broadcasting on every network interface. The others try the addresses in a series they share first, and fall back to the rest.

As long as two PCs can reach each other on some address, they find each other. No router or other configuration is needed.

## Virtual machines

A virtual machine behaves like another PC when it has its own address on a network the host can reach, for example a VirtualBox *host-only* or *bridged* adapter. Windows treats a host-only network as a public network, so press **Allow** in AntarShare on both the host and the virtual machine.
