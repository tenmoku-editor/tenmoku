# A sample of Verse, the language of Unreal Editor for Fortnite.
using { /Fortnite.com/Devices }
using { /Verse.org/Simulation }
using { /UnrealEngine.com/Temporary/Diagnostics }

<# An inline block comment #> MaxRounds<public> : int = 3

<# A block comment over several lines
   <# with a nested one inside #>
   and still the outer comment #>
StartScore : int = 0

<#>
    An indented comment: this line belongs to it,
    and so does this one.
Greeting : string = "Hello,\tworld!\n"

scoring<public> := module:
    bonus<public> : int = 10
    award<public>(Points : int)<transacts> : int = Points + bonus

team_color := enum{ Red, Blue }

game_phase<public> := enum:
    Waiting
    Playing
    Finished

damageable := interface:
    TakeDamage(Amount : float)<transacts> : void

score_entry := struct:
    Name : string = ""
    Points : int = 0

round_tracker := class<concrete>(damageable):
    var Health : float = 100.0
    var Rounds : int = 0

    TakeDamage<override>(Amount : float)<transacts> : void =
        set Health -= Amount
        if (Health <= 0.0):
            set Rounds += 1

arena_device<public> := class<concrete>(creative_device):
    @editable
    StartButton : button_device = button_device{}

    @editable_number(int):
        MinValue := option{1}
        MaxValue := option{10}
    RoundCount<public> : int = 3

    var Score<private> : int = 0
    Scores : []int = array{3, 1, 4, 1, 5}
    Bonuses : [string]int = map{"gold" => 3, "silver" => 2}
    Origin : tuple(int, int) = (0, 0)
    Initial : char = 'V'
    Phase : game_phase = game_phase.Waiting

    OnBegin<override>()<suspends> : void =
        Print("Score: {Score} of {MaxRounds}")
        spawn{ CountDown(10) }
        race:
            Sleep(30.0)
            StartButton.InteractedWithEvent.Await()
        sync:
            Sleep(1.0)
            Sleep(2.0)
        rush:
            Sleep(0.5)
            Sleep(0.25)
        branch:
            CountDown(5)
        RunRounds()

    CountDown<private>(Seconds : int)<suspends> : void =
        for (I := 0..Seconds - 1):
            Print("Left: {Seconds - I}")
            Sleep(1.0)

    IsPositive<private>(Value : int)<decides><transacts> : void =
        Value > 0

    FirstPositive<private>()<decides><transacts> : int =
        First := Scores[0]
        IsPositive[First]
        First

    RunRounds<private>()<suspends> : void =
        var Count : int = 0
        loop:
            set Count += 1
            if (Count > MaxRounds):
                break
            Sleep(1.0)

    Tally<private>() : int =
        var Total : int = 0
        for (Item : Scores, Item > 0):
            set Total += Item
        if (X := Scores[0]):
            set Total += X
        else if (Gold := Bonuses["gold"]):
            set Total += Gold
        else:
            set Total -= 1
        if (Value := FirstPositive[]) { set Total += Value }
        Maybe : ?int = option{ Total }
        if (Got := Maybe?):
            set Total += Got
        if (false?):
            Print("never")
        Total

    Describe<private>(Phase : game_phase) : string =
        case (Phase):
            game_phase.Waiting => "waiting"
            game_phase.Playing => "playing"
            _ => "done"

    Reset<private>() : void =
        block:
            set Score = 0
        block { set Score = StartScore }
        if. Score > 0 then Print("reset")
