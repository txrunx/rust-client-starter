![A day of one van on the map, with numbered stops](/docs/fleet.jpg)

## What it does

- Shows all vehicles on one map: which ones drive, how fast, and how long the others have been standing.
- Listens to phones with the free app Traccar Client, and to built-in trackers that speak GT06 or Teltonika.
- Finds trips and stops by itself. Each day has a map, a timeline, the distance and the highest speed.
- Lists all trips from one place to another, as a file for Excel too.
- Knows your places, like the depot or a customer. You choose them by clicking on the map.
- Sends an alert when a vehicle arrives, leaves or drives faster than its limit.
- Shares where one vehicle is by a secret link that ends by itself, for a customer who waits.
- Takes positions that a tracker saved while it had no network, and puts them in the right order.
- Deletes positions after 90 days, or as many as you choose.

It is inspired by Traccar and written from scratch.

## Your first vehicle, with a phone

1. Open **Map**, then **Add a vehicle**. Give it a name and leave the tracker number empty.
2. The page now shows a server address and a number. Enter both in the app Traccar Client, and start it.
3. The vehicle appears on the map with the first position.

The phone has to reach this program. On the internet that means a public address with HTTPS. In the same Wi-Fi, the address of your computer is enough for a test.

## Built-in trackers

1. Open a port in `client.toml`, and restart:

   ```toml
   [fleet]
   gt06 = "0.0.0.0:5023"
   teltonika = "0.0.0.0:5027"
   ```

2. Let the port through the firewall. Set the address and port in the tracker, with its app or a text message. Its manual says how.
3. Set the tracker to UTC (time zone 0). Otherwise its positions seem to come from the future, and the vehicle's page tells you so.
4. A tracker that calls and isn't added yet appears on the map page with its number. Choose **Add it**.

## Tell the people who drive

Following a vehicle means following a person. In many countries you must tell drivers before you start, have a reason for it, and not follow them in their free time. Ask someone who knows the local law, and keep positions only as long as you need them.

## The map

The maps come from OpenStreetMap. This program fetches each piece once and keeps it, so browsers only talk to your own site. Their server is run by volunteers and is meant for light use. For many users, choose a paid map service and enter its address under `tiles`, and its name under `tiles_by`.

## Know the limits

- It was tested with recorded messages of GT06 and Teltonika trackers, not with a real tracker or phone yet.
- It speaks these two languages of trackers only. The original Traccar knows more than 200.
- It can't send commands to trackers, like stopping an engine.
- Trackers send without a password. Someone who knows a tracker number could send wrong positions, so keep the numbers private.
- Stops show the name of a place or its position, but not a street address.
- Distances are measured between positions, so they are a little shorter than on the odometer.
- Stops shorter than five minutes count as part of the trip.
- It doesn't know who drives. Use the note of the vehicle for that.
- Everyone with an account sees all vehicles. Only editors change them.
