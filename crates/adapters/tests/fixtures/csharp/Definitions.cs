namespace Outer.Inner;

partial class Repository<T>
{
    class Nested
    {
        void Refresh() {}
        void Refresh(int count) {}
    }

    Repository() {}
    int Count { get; set; }
    int left, right;
    event System.Action Started, Stopped;
    event System.Action Updated { add {} remove {} }
}

record Entry(int Id);
record struct Point(int X);
struct Position {}
interface IStore {}
enum State { Ready }
delegate void Callback();
