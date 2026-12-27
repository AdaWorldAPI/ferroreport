using System;

namespace CristianEncarnacion.Ferroreport;

/// <summary>A report could not be rendered: the message says why, in the engine's words.</summary>
public class FerroreportException : Exception
{
    /// <summary>An error without a message of its own.</summary>
    public FerroreportException()
    {
    }

    /// <summary>An error with a message.</summary>
    /// <param name="message">What went wrong.</param>
    public FerroreportException(string message)
        : base(message)
    {
    }

    /// <summary>An error caused by another one.</summary>
    /// <param name="message">What went wrong.</param>
    /// <param name="innerException">The error that caused it, such as the one of your own rows.</param>
    public FerroreportException(string message, Exception? innerException)
        : base(message, innerException)
    {
    }
}
